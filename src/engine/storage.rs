use async_trait::async_trait;
use zumic_error::SessionError;

use crate::{
    auth::session::{SessionData, SessionId},
    GeoPoint, Sds, StoreResult, Value,
};

/// Трейт `Storage` определяет интерфейс для реализаций хранилища
/// ключ-значение.
///
/// # Errors
pub trait Storage {
    /// Устанавливает значение по заданному ключу.
    ///
    /// # Errors
    fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()>;

    /// Возвращает значение по заданному ключу, либо `None`, если ключ не
    /// существует.
    ///
    /// # Errors
    fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>>;

    /// Удаляет ключ из хранилища.
    ///
    /// # Errors
    fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool>;

    /// # Errors
    fn incr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64>;

    /// # Errors
    fn incrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64>;

    /// # Errors
    fn decr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64>;

    /// # Errors
    fn decrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64>;

    /// Устанавливает несколько пар ключ-значение за одну операцию.
    ///
    /// # Errors
    fn mset(
        &self,
        entries: Vec<(&Sds, Value)>,
    ) -> StoreResult<()>;

    /// Возвращает значения для списка ключей.
    ///
    /// # Errors
    fn mget(
        &self,
        keys: &[&Sds],
    ) -> StoreResult<Vec<Option<Value>>>;

    /// Переименовывает ключ.
    ///
    /// # Errors
    fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()>;

    /// Переименовывает ключ только в том случае, если новый ключ ещё не
    /// существует. Возвращает `true`, если переименование удалось, `false`
    /// — если целевой ключ уже существует.
    ///
    /// # Errors
    fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool>;

    /// Очищает базу данных, удаляя все ключи.
    ///
    /// # Errors
    fn flushdb(&self) -> StoreResult<()>;

    /// Очищает базу данных, удаляя все ключи.
    ///
    /// # Errors
    fn dbsize(&self) -> StoreResult<usize>;

    /// Сохраняет состояние базы данных на диск (для персистентных хранилищ).
    ///
    /// # Errors
    fn save(&self) -> StoreResult<()>;

    /// Добавляет точку в гео-множество.
    ///
    /// # Errors
    fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool>;

    /// Расстояние между двумя членами множества.
    ///
    /// # Errors
    fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>>;

    /// Возвращает координаты члена, либо `None`.
    ///
    /// # Errors
    fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>>;

    /// Ищет по радиусу от произвольной точки.
    ///
    /// # Errors
    fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// Ищет по радиусу от координат существующего member.
    ///
    /// # Errors
    fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// # Errors
    fn sadd(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize>;

    /// # Errors
    fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>>;

    /// # Errors
    fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize>;

    /// # Errors
    fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool>;

    /// # Errors
    fn srem(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize>;

    /// # Errors
    fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;

    /// # Errors
    fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
}

/// Трейт `AsyncStorage` определяет интерфейс для реализаций хранилища
/// ключ-значение.
#[async_trait]
pub trait AsyncStorage: Send + Sync + 'static {
    async fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()>;

    async fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>>;

    async fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool>;

    async fn mset(
        &self,
        entries: Vec<(Sds, Value)>,
    ) -> StoreResult<()>;

    async fn mget(
        &self,
        keys: Vec<Sds>,
    ) -> StoreResult<Vec<Option<Value>>>;

    async fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()>;

    async fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool>;

    async fn flushdb(&self) -> StoreResult<()>;

    async fn dbsize(&self) -> StoreResult<usize>;

    async fn save(&self) -> StoreResult<()>;

    // GEO методы
    async fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool>;

    async fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>>;

    async fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>>;

    async fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    async fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    async fn sadd(
        &self,
        key: &Sds,
        members: Vec<Sds>,
    ) -> StoreResult<usize>;
    async fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>>;
    async fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize>;
    async fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool>;
    async fn srem(
        &self,
        key: &Sds,
        members: Vec<Sds>,
    ) -> StoreResult<usize>;
    async fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
    async fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
}

pub trait SessionStorage: Send + Sync {
    /// Сохраняет сессию в хранилище.
    ///
    /// # Errors
    fn insert_session(
        &self,
        id: SessionId,
        data: SessionData,
    ) -> Result<(), SessionError>;

    /// Получает сессию по ID.
    fn get_session(
        &self,
        id: &SessionId,
    ) -> Option<SessionData>;

    /// Удаляет сессию по ID.
    fn remove_session(
        &self,
        id: &SessionId,
    ) -> Option<SessionData>;

    /// # Errors
    fn with_session<R>(
        &self,
        id: &SessionId,
        f: impl FnOnce(&mut SessionData) -> R,
    ) -> Result<R, SessionError>;

    /// Возвращает список всех сессий для заданного пользователя.
    fn get_user_sessions(
        &self,
        username: &str,
    ) -> Vec<(SessionId, SessionData)>;

    /// Удаляет все сессии указанного пользователя.
    fn remove_user_sessions(
        &self,
        username: &str,
    ) -> usize;

    /// Удаляет все истёкшие сессии.
    fn cleanup_expired(&self) -> usize;

    /// Возвращает общее количество сессий в хранилище.
    fn len_session(&self) -> usize;

    /// Проверяет, пусто ли хранилище.
    fn is_empty(&self) -> bool {
        self.len_session() == 0
    }
}
