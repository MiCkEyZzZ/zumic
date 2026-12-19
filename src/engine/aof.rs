//! Append-only file (AOF) journal for the storage engine.
//!
//! Provides [`AofLog`] for writing set/del operations with checksums and sync
//! policies, replay and rewrite helpers, integrity validation and repair, plus
//! the corresponding operations, policies, and metrics types.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read, Seek, Write},
    path::Path,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use tempfile::NamedTempFile;

use crate::engine::aof_integrity::{
    AofValidator, IntegrityStats, RepairMode, RepairResult, ValidationResult,
};

/// Magic number for the AOF2 format, which includes checksumming for each
/// record.
const MAGIC: &[u8; 4] = b"AOF2";

/// Operation codes used in the AOF log.
#[repr(u8)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AofOp {
    /// Sets a key-value pair (analogous to the `SET` command).
    Set = 1,

    /// Removes a key (analogous to the `DEL` command).
    Del = 2,
}

/// AOF sync policy.
#[derive(Debug, Clone, Copy)]
pub enum SyncPolicy {
    /// Flush and synchronize the AOF file after every command.
    ///
    /// Provides the strongest durability guarantee at the cost of write
    /// throughput.
    Always,

    /// Flush buffered AOF data periodically in the background.
    EverySec,

    /// Never flush explicitly (rely on the OS and page cache).
    No,
}

/// Policy for handling damaged entries during reply/replay.
#[derive(Debug, Clone, Copy)]
pub enum CorruptionPolicy {
    /// Stop at the first error (strict mode).
    Strict,

    /// Skip the corrupted entry and continue.
    Skip,

    /// Log errors but continue (for debugging).
    Log,
}

/// AOF journal metrics.
#[derive(Debug, Default)]
pub struct AofMetrics {
    /// Total number of operations (SET + DEL).
    pub ops_total: usize,

    /// Number of `SET` operations.
    pub ops_set: usize,

    /// Number of `DEL` operations.
    pub ops_del: usize,

    /// Number of flush calls.
    pub flush_count: usize,

    /// Number of flush errors.
    pub flush_errors: usize,

    /// Total time of all flush operations in nanoseconds.
    pub flush_total_ns: u64,

    /// Integrity check statistics.
    pub integrity: IntegrityStats,

    /// Number of records skipped during replay due to corruption.
    pub replay_skipped: usize,

    /// Last integrity check time in seconds since the Unix epoch.
    pub last_integrity_check: u64,
}

/// The main AOF journal structure.
pub struct AofLog {
    /// Buffered writer protected by a mutex for thread safety.
    writer: Arc<Mutex<BufWriter<File>>>,

    /// Reader used to replay operations from the start of the file.
    reader: File,

    /// The chosen sync policy.
    policy: SyncPolicy,

    /// Corruption handling policy.
    corruption_policy: CorruptionPolicy,

    /// Channel used to stop the background flusher (for `EverySec`).
    flusher_stop_tx: Option<Sender<()>>,

    /// Handle of the background flusher thread, to wait for its completion.
    flusher_handle: Option<JoinHandle<()>>,

    /// Validator used for integrity checks.
    validator: AofValidator,

    /// Time of the last activity (seconds since the Unix epoch).
    last_activity: AtomicU64,

    /// Metrics: total operations counter.
    metrics_ops_total: AtomicUsize,

    /// Metrics: SET operations counter.
    metrics_ops_set: AtomicUsize,

    /// Metrics: DEL operations counter.
    metrics_ops_del: AtomicUsize,

    /// Metrics: flush counter.
    metrics_flush_count: Arc<AtomicUsize>,

    /// Metrics: flush errors counter.
    metrics_flush_errors: Arc<AtomicUsize>,

    /// Metrics: total flush time in nanoseconds.
    metrics_flush_total_ns: Arc<AtomicU64>,

    /// Metrics: replay skipped counter.
    metrics_replay_skipped: AtomicUsize,

    /// Metrics: last integrity check time in seconds.
    metrics_last_integrity_check: AtomicU64,
}

impl AofLog {
    /// Opens (or creates) an AOF file at the given path.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` on an invalid header or open failure.
    pub fn open<P: AsRef<Path>>(
        path: P,
        policy: SyncPolicy,
        corruption_policy: CorruptionPolicy,
    ) -> io::Result<Self> {
        // Читаем или создаём файл для проверки заголовка и для replay.
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)?;

        {
            let mut header = [0u8; 4];
            let n = file.read(&mut header)?;
            if n == 4 {
                if &header != MAGIC {
                    // backward compat AOF1
                    if &header == b"AOF1" {
                        eprintln!("Warning: Found AOF1 format. Consider upgrading to AOF2 for integrity protection.");
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Invalid AOF magic header: {header:?}"),
                        ));
                    }
                }
            } else if n == 0 {
                // New empty file -> write magic
                file.seek(io::SeekFrom::Start(0))?;
                file.write_all(MAGIC)?;
                file.flush()?;
            } else {
                // Partial header -> consider file corrupted
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Partial AOF header ({} bytes): {:?}", n, &header[..n]),
                ));
            }
        }
        file.seek(io::SeekFrom::Start(0))?;
        let reader = file;

        let write_file = OpenOptions::new().create(true).append(true).open(&path)?;
        let writer = Arc::new(Mutex::new(BufWriter::new(write_file)));

        let mut log = AofLog {
            writer: Arc::clone(&writer),
            reader,
            policy,
            corruption_policy,
            validator: AofValidator::new(),
            flusher_stop_tx: None,
            flusher_handle: None,
            last_activity: AtomicU64::new(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            ),
            metrics_ops_total: AtomicUsize::new(0),
            metrics_ops_set: AtomicUsize::new(0),
            metrics_ops_del: AtomicUsize::new(0),
            metrics_flush_count: Arc::new(AtomicUsize::new(0)),
            metrics_flush_errors: Arc::new(AtomicUsize::new(0)),
            metrics_flush_total_ns: Arc::new(AtomicU64::new(0)),
            metrics_replay_skipped: AtomicUsize::new(0),
            metrics_last_integrity_check: AtomicU64::new(0),
        };

        // Start the background flusher for the EverySec policy.
        if let SyncPolicy::EverySec = policy {
            let (tx, rx): (Sender<()>, Receiver<()>) = mpsc::channel();

            log.flusher_stop_tx = Some(tx);

            let writer_clone = Arc::clone(&writer);
            let flush_count = Arc::clone(&log.metrics_flush_count);
            let flush_errors = Arc::clone(&log.metrics_flush_errors);
            let flush_total_ns = Arc::clone(&log.metrics_flush_total_ns);
            let handle = thread::spawn(move || loop {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }

                let start = Instant::now();
                let result = match writer_clone.lock() {
                    Ok(mut guard) => guard.flush().and_then(|()| guard.get_ref().sync_data()),
                    Err(_) => Err(io::Error::other("AOF writer mutex poisened")),
                };

                flush_count.fetch_add(1, Ordering::Relaxed);
                flush_total_ns.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);

                if result.is_err() {
                    flush_errors.fetch_add(1, Ordering::Relaxed);
                }
            });

            log.flusher_handle = Some(handle);
        }

        Ok(log)
    }

    /// Creates an AOF file with default parameters.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` on open failure.
    pub fn open_default<P: AsRef<Path>>(path: P) -> io::Result<Self> {
        Self::open(path, SyncPolicy::EverySec, CorruptionPolicy::Log)
    }

    /// Appends a `SET` operation to the AOF journal with a key and value.
    ///
    /// # Errors
    ///
    /// - Returns an `io::Error` if writing to the journal or flushing the
    ///   buffer fails.
    ///
    /// # Panics
    ///
    /// Panics if the writer mutex has been poisoned.
    pub fn append_set(
        &mut self,
        key: &[u8],
        value: &[u8],
    ) -> io::Result<()> {
        self.metrics_ops_total
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.metrics_ops_set
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        // Создаем payload для checksum вычисления
        let mut payload = Vec::new();
        payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
        payload.extend_from_slice(key);
        payload.extend_from_slice(&(value.len() as u32).to_be_bytes());
        payload.extend_from_slice(value);

        // Вычисляем checksum
        let checksum = self.validator.compute_checksum(&payload);

        {
            let mut buf = self.writer.lock().unwrap();
            // Записываем: operation + checksum + payload
            buf.write_all(&[AofOp::Set as u8])?;
            Self::write_32(&mut *buf, checksum)?;
            buf.write_all(&payload)?;
        }

        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.last_activity.store(now_s, Ordering::Relaxed);

        self.maybe_flush()
    }

    /// Appends a `DEL` operation to the AOF journal with a key.
    ///
    /// # Errors
    ///
    /// - `io::Error` if writing to the journal or flushing the buffer fails.
    ///
    /// # Panics
    ///
    /// Panics if the writer mutex has been poisoned.
    pub fn append_del(
        &mut self,
        key: &[u8],
    ) -> io::Result<()> {
        self.metrics_ops_total
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.metrics_ops_del
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        let mut payload = Vec::new();
        payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
        payload.extend_from_slice(key);

        let checksum = self.validator.compute_checksum(&payload);

        {
            let mut buf = self.writer.lock().unwrap();
            buf.write_all(&[AofOp::Del as u8])?;
            Self::write_32(&mut *buf, checksum)?;
            buf.write_all(&payload)?;
        }

        let now_s = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.last_activity.store(now_s, Ordering::Relaxed);
        self.maybe_flush()
    }

    /// Replays all operations from the AOF journal from the beginning.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` on file read errors or invalid data.
    pub fn replay<F>(
        &mut self,
        f: F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        self.reader.seek(io::SeekFrom::Start(0))?;
        let mut header = [0u8; 4];
        self.reader.read_exact(&mut header)?;

        let is_aof1 = &header == b"AOF1";
        let is_aof2 = &header == MAGIC;

        if !is_aof1 && !is_aof2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Bad AOF header: {header:?}"),
            ));
        }

        let mut buf = Vec::new();
        self.reader.read_to_end(&mut buf)?;

        if is_aof1 {
            self.replay_aof1_format(&buf, f)
        } else {
            self.replay_aof2_format(&buf, f)
        }
    }

    /// Compacts the AOF journal, writing only the live keys.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` on write or file replacement failure.
    ///
    /// # Panics
    pub fn rewrite<I, P>(
        &mut self,
        path: P,
        live: I,
    ) -> io::Result<()>
    where
        I: IntoIterator<Item = (Vec<u8>, Vec<u8>)>,
        P: AsRef<Path>,
    {
        let path = path.as_ref();
        // 1. Создаём временный файл, в той же директории.
        let mut tmp = NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))?;
        // 2. Записываем MAGIC
        tmp.write_all(MAGIC)?;
        tmp.flush()?;
        // 3. Записываем только SET-операции для каждого живого key/value.
        for (key, value) in live {
            // Создаём payload
            let mut payload = Vec::new();
            payload.extend_from_slice(&(key.len() as u32).to_be_bytes());
            payload.extend_from_slice(&key);
            payload.extend_from_slice(&(value.len() as u32).to_be_bytes());
            payload.extend_from_slice(&value);

            // Вычисляем checksum
            let checksum = self.validator.compute_checksum(&payload);

            // Записываем: op + checksum + payload
            tmp.write_all(&[AofOp::Set as u8])?;
            Self::write_32(&mut tmp, checksum)?;
            tmp.write_all(&payload)?;
        }
        tmp.flush()?;

        // Перед атомарной заменой - убедимся, что текущий writer зафлашен,
        // чтобы избежать состояния, когда старый writer держит данные в буфере.
        {
            let mut guard = self.writer.lock().unwrap();
            let _ = guard.flush();
        }

        // Атомарно заменяем старый файл.
        tmp.persist(path)?;

        // После замены - нужно обновить writer и reader в AofLog:
        // Закрываем текущие дескрипторы, открываем новый файл.
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(path)?;
        file.seek(io::SeekFrom::Start(0))?;
        self.reader = file;

        // Обновляем writer внутри Arc<Mutex<...>>
        let writer_file = OpenOptions::new().create(true).append(true).open(path)?;
        let mut guard = self.writer.lock().unwrap();
        *guard = BufWriter::new(writer_file);

        Ok(())
    }

    /// Returns the current AOF journal metrics.
    ///
    /// # Returns
    ///
    /// - Returns an [`AofMetrics`] with up-to-date values of all counters.
    pub fn metrics(&self) -> AofMetrics {
        AofMetrics {
            ops_total: self.metrics_ops_total.load(Ordering::Relaxed),
            ops_set: self.metrics_ops_set.load(Ordering::Relaxed),
            ops_del: self.metrics_ops_del.load(Ordering::Relaxed),
            flush_count: self.metrics_flush_count.load(Ordering::Relaxed),
            flush_errors: self.metrics_flush_errors.load(Ordering::Relaxed),
            flush_total_ns: self.metrics_flush_total_ns.load(Ordering::Relaxed),
            integrity: self.validator.stats().clone(),
            replay_skipped: self.metrics_replay_skipped.load(Ordering::Relaxed),
            last_integrity_check: self.metrics_last_integrity_check.load(Ordering::Relaxed),
        }
    }

    /// Performs a full integrity check of the AOF file.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` on file read errors or corrupted data.
    pub fn verify_integrity(&mut self) -> io::Result<IntegrityStats> {
        self.validator.reset_stats();

        // Читаем файл без вызова callback ф-ий, только для валидации
        let mut dummy_callback = |_op, _key, _val| {};
        self.replay(&mut dummy_callback)?;

        Ok(self.validator.stats().clone())
    }

    /// Performs AOF file repair with the specified strategy.
    ///
    /// # Errors
    ///
    /// - Returns `Err(io::Error)` in strict mode on a critical read error.
    pub fn repair<P: AsRef<Path>>(
        &mut self,
        path: P,
        mode: RepairMode,
    ) -> io::Result<RepairResult> {
        let original_policy = self.corruption_policy;

        // Устанавливаем политику в зависимости от режима repair
        self.corruption_policy = match mode {
            RepairMode::Skip => CorruptionPolicy::Skip,
            RepairMode::Strict => CorruptionPolicy::Strict,
            RepairMode::Recover => CorruptionPolicy::Log,
        };

        let mut messages = Vec::new();
        let mut recovered_data = std::collections::HashMap::new();

        // Собираем все валидные записи
        let repair_result = self.replay(|op, key, val| match op {
            AofOp::Set => {
                if let Some(value) = val {
                    recovered_data.insert(key, value);
                }
            }
            AofOp::Del => {
                recovered_data.remove(&key);
            }
        });

        let stats = self.validator.stats().clone();
        let was_modified = stats.corrupted > 0 || stats.truncated > 0;

        // Если нашли проблемы и режим позволяет, перезаписываем файл
        if was_modified && !matches!(mode, RepairMode::Strict) {
            match self.rewrite(&path, recovered_data) {
                Ok(()) => {
                    messages.push("AOF file successfully repaired and rewritten".to_string());
                }
                Err(e) => {
                    messages.push(format!("Failed to rewrite repaired AOF: {e}"));
                }
            }
        }

        if stats.corrupted > 0 {
            messages.push(format!("Found {} corrupted records", stats.corrupted));
        }
        if stats.truncated > 0 {
            messages.push(format!("Found {} truncated records", stats.truncated));
        }
        if stats.skipped > 0 {
            messages.push(format!("Skipped {} invalid records", stats.skipped));
        }

        // Восстанавливаем оригинальную политику
        self.corruption_policy = original_policy;

        if matches!(mode, RepairMode::Strict) {
            repair_result?;

            Ok(RepairResult {
                stats,
                modified: was_modified,
                messages,
            })
        } else {
            Ok(RepairResult {
                stats,
                modified: was_modified,
                messages,
            })
        }
    }

    /// Flushes buffered AOF data without stopping the background flusher.
    ///
    /// Applies the configured synchronization policy:
    /// - `Always` and `EverySec` synchronize file data to stable storage.
    /// - `No` flushes the userspace buffer without calling `sync_data`.
    ///
    /// # Errors
    ///
    /// - Returns an I/O error if flushing or synchronizing the AOF file fails.
    pub fn flush(&mut self) -> io::Result<()> {
        let start = Instant::now();
        let sync_to_disk = !matches!(self.policy, SyncPolicy::No);
        let result = {
            let mut writer = self
                .writer
                .lock()
                .map_err(|_| io::Error::other("AOF writer mutex poisoned"))?;

            writer.flush().and_then(|()| {
                if sync_to_disk {
                    writer.get_ref().sync_data()
                } else {
                    Ok(())
                }
            })
        };

        self.metrics_flush_count.fetch_add(1, Ordering::Relaxed);
        self.metrics_flush_total_ns
            .fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);

        if result.is_err() {
            self.metrics_flush_errors.fetch_add(1, Ordering::Relaxed);
        }

        result
    }

    /// Stops the background flusher and synchronizes pending AOF data.
    ///
    /// # Errors
    ///
    /// - Return an I/O error if flushing or synchronizing the AOF file fails.
    pub fn sync(&mut self) -> io::Result<()> {
        // Stop the background worker before perfoming the final sync
        if let Some(tx) = self.flusher_stop_tx.take() {
            let _ = tx.send(());
        }

        if let Some(handle) = self.flusher_handle.take() {
            handle
                .join()
                .map_err(|_| io::Error::other("AOF background flusher thread panicked"))?;
        }

        self.flush()
    }

    /// Writes a `u32` in big-endian format.
    #[inline]
    fn write_32<W: Write>(
        w: &mut W,
        v: u32,
    ) -> io::Result<()> {
        w.write_all(&v.to_be_bytes())
    }

    /// Safely reads a `u32` in big-endian format from a buffer.
    #[inline]
    fn read_u32(
        buf: &[u8],
        pos: &mut usize,
    ) -> io::Result<u32> {
        if *pos + 4 > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Unexpected EOF while reading u32",
            ));
        }
        let mut arr = [0u8; 4];
        arr.copy_from_slice(&buf[*pos..*pos + 4]);
        *pos += 4;
        Ok(u32::from_be_bytes(arr))
    }

    /// Performs a flush according to the current sync policy.
    fn maybe_flush(&self) -> io::Result<()> {
        match self.policy {
            SyncPolicy::Always => {
                let start = Instant::now();
                let mut buf = self.writer.lock().unwrap();
                let res = buf.flush().and_then(|()| buf.get_ref().sync_data());
                let dur = start.elapsed().as_nanos() as u64;
                self.metrics_flush_count.fetch_add(1, Ordering::Relaxed);
                self.metrics_flush_total_ns
                    .fetch_add(dur, Ordering::Relaxed);
                if res.is_err() {
                    self.metrics_flush_errors.fetch_add(1, Ordering::Relaxed);
                }

                res
            }
            SyncPolicy::EverySec | SyncPolicy::No => Ok(()),
        }
    }

    /// Replays the AOF log in the legacy AOF1 format (without checksum).
    fn replay_aof1_format<F>(
        &mut self,
        buf: &[u8],
        mut f: F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        let mut pos = 0;

        while pos < buf.len() {
            if let Err(e) = self.replay_aof1_record(buf, &mut pos, &mut f) {
                match self.corruption_policy {
                    CorruptionPolicy::Strict => return Err(e),
                    CorruptionPolicy::Skip | CorruptionPolicy::Log => {
                        if matches!(self.corruption_policy, CorruptionPolicy::Log) {
                            eprintln!("AOF replay warning: {e}, skipping record at position {pos}");
                        }
                        self.metrics_replay_skipped.fetch_add(1, Ordering::Relaxed);
                        // Попытка перейти к следующей потенциальной записи с
                        // помощью эвристики.
                        if let Some(next_pos) = self.find_next_valid_record(buf, pos) {
                            pos = next_pos;

                            continue;
                        }

                        // не нашли - выходим
                        break;
                    }
                }
            }
        }

        Ok(())
    }

    #[allow(clippy::unused_self)]
    /// Replays a single record in the legacy AOF1 format.
    fn replay_aof1_record<F>(
        &self,
        buf: &[u8],
        pos: &mut usize,
        f: &mut F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        if *pos >= buf.len() {
            return Ok(());
        }

        let op = AofOp::try_from(buf[*pos])?;

        *pos += 1;

        let key_len = Self::read_u32(buf, pos)? as usize;

        if *pos + key_len > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Truncated key data",
            ));
        }

        let key = buf[*pos..*pos + key_len].to_vec();

        *pos += key_len;

        let val = if op == AofOp::Set {
            let vlen = Self::read_u32(buf, pos)? as usize;

            if *pos + vlen > buf.len() {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Truncated value data",
                ));
            }

            let v = buf[*pos..*pos + vlen].to_vec();

            *pos += vlen;

            Some(v)
        } else {
            None
        };

        f(op, key, val);

        Ok(())
    }

    /// Replays the AOF log in the current AOF2 format (with checksum).
    fn replay_aof2_format<F>(
        &mut self,
        buf: &[u8],
        mut f: F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        let mut pos = 0;

        self.metrics_last_integrity_check.store(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            Ordering::Relaxed,
        );

        while pos < buf.len() {
            match self.replay_aof2_record(buf, &mut pos, &mut f) {
                Ok(()) => {}
                Err(e) => {
                    match self.corruption_policy {
                        CorruptionPolicy::Strict => return Err(e),
                        CorruptionPolicy::Skip | CorruptionPolicy::Log => {
                            if matches!(self.corruption_policy, CorruptionPolicy::Log) {
                                eprintln!("AOF replay integrity error: {e}, skipping record at position {pos}");
                            }
                            // mark skipped in validator stats and metrics
                            self.validator.mark_skipped();
                            self.metrics_replay_skipped.fetch_add(1, Ordering::Relaxed);

                            // Пытаемся найти следующую валидацию запись
                            if let Some(next_pos) = self.find_next_valid_record(buf, pos) {
                                pos = next_pos;
                            } else {
                                // Не можем найти валидные записи, заканчиваем
                                break;
                            }
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Replays a single record in the current AOF2 format with checksum
    /// validation.
    fn replay_aof2_record<F>(
        &mut self,
        buf: &[u8],
        pos: &mut usize,
        f: &mut F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        if *pos >= buf.len() {
            return Ok(());
        }

        // Находим границы записи
        let record_start = *pos;
        let record_end = self.find_record_end(buf, record_start)?;
        let record_data = &buf[record_start..record_end];

        // Валидируем запись
        let validation_result = self.validator.validate_record(record_data);

        match validation_result {
            ValidationResult::Valid => {
                // Парсим валидную запись
                self.parse_valid_aof2_record(record_data, f)?;
                *pos = record_end;
                Ok(())
            }
            ValidationResult::Corrupted { expected, actual } => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Checksum mismatch: expected 0x{expected:08x}, got 0x{actual:08x}"),
            )),
            ValidationResult::Truncated => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Truncated AOF record",
            )),
            ValidationResult::UnknownOperation(op) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unknown operation code: {op}"),
            )),
            ValidationResult::UnexpectedEof => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Unexpected end of file in AOF record",
            )),
        }
    }

    #[allow(clippy::unnecessary_wraps)]
    #[allow(clippy::unused_self)]
    /// Determines the end of the current AOF2 record.
    fn find_record_end(
        &self,
        buf: &[u8],
        start: usize,
    ) -> io::Result<usize> {
        if start >= buf.len() {
            return Ok(buf.len());
        }

        let mut pos = start;

        // Минимальный размер записи: op(1) + checksum(4) + key_len(4) = 9
        if pos.checked_add(9).is_none_or(|p| p > buf.len()) {
            // not enough bytes => treat as truncated to EOF
            return Ok(buf.len());
        }

        // op + checksum
        pos = pos.checked_add(1 + 4).unwrap();

        // Читаем key_len (проверки на переполнение внутри)
        if pos.checked_add(4).is_none_or(|p| p > buf.len()) {
            return Ok(buf.len());
        }

        let key_len =
            u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
        pos = pos.checked_add(4).unwrap();
        pos = match pos.checked_add(key_len) {
            Some(p) => p,
            None => return Ok(buf.len()), // overflow -> treat truncated
        };
        if pos > buf.len() {
            return Ok(buf.len());
        }

        // Для SET операции читаем val_len
        let op = buf[start]; // op at record start
        if op == AofOp::Set as u8 {
            if pos.checked_add(4).is_none_or(|p| p > buf.len()) {
                return Ok(buf.len());
            }
            let val_len =
                u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
            pos = pos.checked_add(4).unwrap();
            pos = match pos.checked_add(val_len) {
                Some(p) => p,
                None => return Ok(buf.len()),
            };
            if pos > buf.len() {
                return Ok(buf.len());
            }
        }

        Ok(pos.min(buf.len()))
    }

    #[allow(clippy::unused_self)]
    /// Parses a valid AOF2 record and invokes the callback with the parsed
    /// data.
    fn parse_valid_aof2_record<F>(
        &self,
        record_data: &[u8],
        f: &mut F,
    ) -> io::Result<()>
    where
        F: FnMut(AofOp, Vec<u8>, Option<Vec<u8>>),
    {
        let mut pos = 0usize;
        if pos >= record_data.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Empty record"));
        }
        let op = AofOp::try_from(record_data[pos])?;
        pos = pos
            .checked_add(1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "pos overflow"))?;

        // checksum (skip 4)
        if pos.checked_add(4).is_none_or(|p| p > record_data.len()) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated checksum",
            ));
        }
        pos = pos.checked_add(4).unwrap();

        // key_len + key
        let klen = Self::read_u32(record_data, &mut pos)? as usize;
        if pos.checked_add(klen).is_none_or(|p| p > record_data.len()) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated key",
            ));
        }
        let key = record_data[pos..pos + klen].to_vec();
        pos = pos.checked_add(klen).unwrap();

        let val = if op == AofOp::Set {
            let vlen = Self::read_u32(record_data, &mut pos)? as usize;
            if pos.checked_add(vlen).is_none_or(|p| p > record_data.len()) {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated value",
                ));
            }
            let v = record_data[pos..pos + vlen].to_vec();
            // pos = pos.checked_add(vlen).unwrap(); // not necessary after last
            // read
            Some(v)
        } else {
            None
        };

        f(op, key, val);
        Ok(())
    }

    #[allow(clippy::unused_self)]
    /// Finds the next potentially valid record in the buffer after an error.
    fn find_next_valid_record(
        &self,
        buf: &[u8],
        start_pos: usize,
    ) -> Option<usize> {
        // Простая эвристика: ищем следующий байт, который может быть валидной
        // операцией
        for pos in start_pos + 1..buf.len() {
            let potential_op = buf[pos];
            if potential_op == 1 || potential_op == 2 {
                // Проверяем что у нас достаточно данных для минимальной записи
                if pos + 9 <= buf.len() {
                    return Some(pos);
                }
            }
        }
        None
    }
}

impl TryFrom<u8> for AofOp {
    type Error = io::Error;

    /// Converts an operation byte into an [`AofOp`].
    ///
    /// # Errors
    ///
    /// - Returns an error if the byte is not a known operation code.
    fn try_from(v: u8) -> io::Result<Self> {
        match v {
            1 => Ok(AofOp::Set),
            2 => Ok(AofOp::Del),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unknown AOF op: {v}"),
            )),
        }
    }
}

impl Drop for AofLog {
    fn drop(&mut self) {
        if let Err(error) = self.sync() {
            eprintln!("Failed to synchronize AOF during drop: {error}");
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;

    fn run_append_replay(policy: SyncPolicy) -> io::Result<()> {
        let temp_file = NamedTempFile::new()?;
        let path = temp_file.path();

        {
            let mut log = AofLog::open(path, policy, CorruptionPolicy::Log)?;

            log.append_set(b"kin", b"dzadza")?;
            log.append_del(b"kin")?;
        }

        {
            let mut log = AofLog::open(path, policy, CorruptionPolicy::Log)?;
            let mut seq = Vec::new();

            log.replay(|op, key, val| seq.push((op, key, val)))?;

            assert_eq!(seq.len(), 2);
            assert_eq!(seq[0].0, AofOp::Set);
            assert_eq!(&seq[0].1, b"kin");
            assert_eq!(seq[0].2.as_deref(), Some(b"dzadza".as_ref()));
            assert_eq!(seq[1].0, AofOp::Del);
            assert_eq!(&seq[1].1, b"kin");
            assert!(seq[1].2.is_none());
        }

        Ok(())
    }

    #[test]
    fn test_always_policy() {
        run_append_replay(SyncPolicy::Always).unwrap();
    }

    #[test]
    fn test_everysec_policy() {
        run_append_replay(SyncPolicy::EverySec).unwrap();
    }

    #[test]
    fn test_everysec_background_sync_and_explicit_sync() -> io::Result<()> {
        let temp = NamedTempFile::new()?;
        let path = temp.path();

        {
            let mut log = AofLog::open(path, SyncPolicy::EverySec, CorruptionPolicy::Log)?;

            log.append_set(b"background_key", b"background_value")?;

            // Wait for at least one periodic synchronization.
            let deadline = std::time::Instant::now() + Duration::from_secs(3);

            while log.metrics().flush_count == 0 && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }

            let background_metrics = log.metrics();

            assert!(
                background_metrics.flush_count > 0,
                "background flusher did not synchronize the AOF"
            );
            assert_eq!(background_metrics.flush_errors, 0);

            // Append another record immediately before explicit
            // synchronization.
            log.append_set(b"shutdown_key", b"shutdown_value")?;

            let flush_count_before_sync = log.metrics().flush_count;

            log.sync()?;

            let shutdown_metrics = log.metrics();

            assert!(
                shutdown_metrics.flush_count > flush_count_before_sync,
                "explicit sync did not update flush metrics"
            );
            assert_eq!(shutdown_metrics.flush_errors, 0);

            // Ensure the background worker has actually stopped.
            let flush_count_after_sync = shutdown_metrics.flush_count;

            std::thread::sleep(Duration::from_millis(1100));

            assert_eq!(
                log.metrics().flush_count,
                flush_count_after_sync,
                "background flusher continued after sync"
            );

            // Verify that synchronized records are readable before AofLog is
            // dropped.
            let mut reader = AofLog::open(path, SyncPolicy::No, CorruptionPolicy::Log)?;

            let mut records = Vec::new();

            reader.replay(|op, key, value| {
                records.push((op, key, value));
            })?;

            assert_eq!(records.len(), 2);
            assert_eq!(records[0].0, AofOp::Set);
            assert_eq!(records[0].1, b"background_key");
            assert_eq!(records[0].2.as_deref(), Some(b"background_value".as_ref()));

            assert_eq!(records[1].0, AofOp::Set);
            assert_eq!(records[1].1, b"shutdown_key");
            assert_eq!(records[1].2.as_deref(), Some(b"shutdown_value".as_ref()));
        }

        Ok(())
    }

    #[test]
    fn test_no_policy() {
        run_append_replay(SyncPolicy::No).unwrap();
    }

    #[test]
    fn test_append_multiple_set_under_all_policies() {
        for policy in &[SyncPolicy::Always, SyncPolicy::EverySec, SyncPolicy::No] {
            let temp = NamedTempFile::new().unwrap();
            let path = temp.path();

            {
                let mut log = AofLog::open(path, *policy, CorruptionPolicy::Log).unwrap();

                log.append_set(b"k1", b"v1").unwrap();
                log.append_set(b"k2", b"v2").unwrap();
                log.append_set(b"k3", b"v3").unwrap();
            }
            {
                let mut log = AofLog::open(path, *policy, CorruptionPolicy::Log).unwrap();
                let mut seq = Vec::new();

                log.replay(|op, key, val| seq.push((op, key, val))).unwrap();

                assert_eq!(seq.len(), 3);

                for (i, (k, v)) in [("k1", "v1"), ("k2", "v2"), ("k3", "v3")]
                    .iter()
                    .enumerate()
                {
                    assert_eq!(seq[i].0, AofOp::Set);
                    assert_eq!(&seq[i].1, k.as_bytes());
                    assert_eq!(seq[i].2.as_deref(), Some(v.as_bytes()));
                }
            }
        }
    }

    #[test]
    fn test_rewrite_compacts_log() -> io::Result<()> {
        // Create AOF with duplicate keys and deletions
        let temp = NamedTempFile::new()?;
        let path = temp.path().to_path_buf();
        let mut log = AofLog::open(&path, SyncPolicy::Always, CorruptionPolicy::Log)?;

        log.append_set(b"k1", b"v1")?;
        log.append_set(b"k2", b"v2")?;
        log.append_set(b"k1", b"v1_new")?;
        log.append_del(b"k2")?;
        log.append_set(b"k3", b"v3")?;

        drop(log);

        // Собираем в памяти «живые» пары, как в Storage::new
        let mut live_map = std::collections::HashMap::new();

        {
            let mut rlog = AofLog::open(&path, SyncPolicy::Always, CorruptionPolicy::Log)?;

            rlog.replay(|op, key, val| match op {
                AofOp::Set => {
                    live_map.insert(key, val.unwrap());
                }
                AofOp::Del => {
                    live_map.remove(&key);
                }
            })?;
        }

        // Перезаписываем вызовы
        let mut clog = AofLog::open(&path, SyncPolicy::Always, CorruptionPolicy::Log)?;

        clog.rewrite(&path, live_map.clone())?;

        // После перезаписи журнал должен содержать только фактический SET для
        // каждого ключа
        let mut seq = Vec::new();
        let mut rlog2 = AofLog::open(&path, SyncPolicy::Always, CorruptionPolicy::Log)?;

        rlog2.replay(|op, key, val| seq.push((op, key, val)))?;

        // Проверьте, что порядок может быть любым, но значения должны совпадать
        let mut seen = std::collections::HashMap::new();

        for (op, key, val) in seq {
            assert_eq!(op, AofOp::Set);

            seen.insert(key, val.unwrap());
        }

        assert_eq!(seen, live_map);

        Ok(())
    }

    #[test]
    fn test_metrics_always_policy() -> io::Result<()> {
        let temp = NamedTempFile::new()?;
        let path = temp.path();
        let mut log = AofLog::open(path, SyncPolicy::Always, CorruptionPolicy::Log)?;

        let initial = log.metrics();

        assert_eq!(initial.ops_total, 0);
        assert_eq!(initial.ops_set, 0);
        assert_eq!(initial.ops_del, 0);
        assert_eq!(initial.flush_count, 0);
        assert_eq!(initial.flush_errors, 0);
        assert_eq!(initial.flush_total_ns, 0);

        log.append_set(b"k1", b"v1")?;

        let after_set = log.metrics();

        assert_eq!(after_set.ops_total, 1);
        assert_eq!(after_set.ops_set, 1);
        assert_eq!(after_set.flush_count, 1);
        assert_eq!(after_set.flush_errors, 0);

        log.append_del(b"k1")?;

        let after_del = log.metrics();

        assert_eq!(after_del.ops_total, 2);
        assert_eq!(after_del.ops_del, 1);
        assert_eq!(after_del.flush_count, 2);
        assert_eq!(after_del.flush_errors, 0);

        Ok(())
    }

    #[test]
    fn test_metrics_no_policy() -> io::Result<()> {
        let temp = NamedTempFile::new()?;
        let path = temp.path();
        let mut log = AofLog::open(path, SyncPolicy::No, CorruptionPolicy::Log)?;

        log.append_set(b"k", b"v")?;
        log.append_del(b"k")?;

        let m = log.metrics();

        assert_eq!(m.ops_total, 2);
        assert_eq!(m.ops_set, 1);
        assert_eq!(m.ops_del, 1);
        // При No flush_count остаётся 0
        assert_eq!(m.flush_count, 0, "no flush should be called");
        assert_eq!(m.flush_errors, 0);
        assert_eq!(m.flush_total_ns, 0);

        Ok(())
    }
}
