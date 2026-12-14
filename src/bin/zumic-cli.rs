use std::{net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;
use tracing::debug;
use zumic::{
    client::{ClientConfig, ZumicClient},
    Value as ZumicValue,
};

#[derive(Parser)]
#[command(name = "zumic-cli")]
#[command(author = "Zumic Contributors")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Zumic CLI - Command line client for Zumic server", long_about = None)]
#[command(propagate_version = true)]
struct Cli {
    #[arg(
        short = 'H',
        long,
        default_value = "127.0.0.1",
        env = "ZUMIC_HOST",
        help = "Server host to connect to"
    )]
    host: String,
    #[arg(
        short,
        long,
        default_value = "6174",
        env = "ZUMIC_PORT",
        help = "Server port to connect to"
    )]
    port: u16,
    #[arg(
        short,
        long,
        env = "ZUMIC_PASSWORD",
        help = "Password for authentication (can use the ZUMIC_PASSWORD environment variable)"
    )]
    auth: Option<String>,
    #[arg(long, default_value = "5", help = "Connection timeout in seconds")]
    timeout: u64,
    #[arg(
        long,
        default_value = "30",
        help = "Server response timeout in seconds"
    )]
    read_timeout: u64,
    #[arg(
        long,
        default_value = "10",
        help = "Timeout for sending a command to the server in seconds"
    )]
    write_timeout: u64,
    #[arg(short, long, help = "Enable verbose output for debugging")]
    verbose: bool,
    #[arg(
        short = 'q',
        long,
        help = "Suppress logging (warnings and errors only)"
    )]
    quiet: bool,
    #[arg(
        long,
        value_enum,
        default_value = "pretty",
        help = "Output format of the server response"
    )]
    output: OutputFormat,
    #[command(subcommand)]
    command: Option<Commands>,
    #[arg(help = "Direct command to execute (e.g., 'GET key' or 'SET key value')")]
    args: Vec<String>,
}

/// Формат вывода CLI
#[derive(Clone, Debug, clap::ValueEnum)]
enum OutputFormat {
    Pretty,
    Raw,
    Json,
}

#[derive(Subcommand)]
enum Commands {
    #[command(alias = "i")]
    Interactive {
        #[arg(
            long,
            default_value = "~/.zumic_history",
            help = "File to save command history"
        )]
        history: String,
    },
    #[command(alias = "e")]
    Exec {
        #[arg(required = true, help = "Command to execute (e.g., 'GET key')")]
        args: Vec<String>,
    },
    Ping {
        #[arg(
            short = 'c',
            long,
            default_value = "1",
            help = "Number of pings to send"
        )]
        count: u32,

        #[arg(
            short,
            long,
            default_value = "1000",
            help = "Interval between pings in milliseconds"
        )]
        interval: u64,
    },
    #[command(alias = "status")]
    Info {
        #[arg(help = "Name of the information section (e.g., 'server', 'memory', 'stats')")]
        section: Option<String>,
    },
    Monitor,
    #[command(alias = "bench")]
    Benchmark {
        #[arg(
            short = 'n',
            long,
            default_value = "100000",
            help = "Number of requests for the test"
        )]
        requests: usize,
        #[arg(
            short = 'c',
            long,
            default_value = "50",
            help = "Number of parallel clients"
        )]
        clients: usize,
        #[arg(
            short = 't',
            long,
            default_value = "SET,GET",
            help = "List of commands to test"
        )]
        tests: String,
    },
}

#[derive(Debug, Clone)]
struct CliConfig {
    server_addr: SocketAddr,
    client_config: ClientConfig,
    output_format: OutputFormat,
}

impl TryFrom<&Cli> for CliConfig {
    type Error = anyhow::Error;

    fn try_from(cli: &Cli) -> Result<Self> {
        let server_addr: SocketAddr = format!("{}:{}", cli.host, cli.port)
            .parse()
            .context("Invalid server address format")?;

        let client_config = ClientConfig {
            connect_timeout: Duration::from_secs(cli.timeout),
            read_timeout: Duration::from_secs(cli.read_timeout),
            write_timeout: Duration::from_secs(cli.write_timeout),
            password: cli.auth.clone(),
            username: None,
        };

        Ok(Self {
            server_addr,
            client_config,
            output_format: cli.output.clone(),
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    init_logging(cli.verbose, cli.quiet)?;

    let should_print_banner = matches!(cli.command, Some(Commands::Interactive { .. }));

    if should_print_banner {
        print_banner();
    }

    let config = CliConfig::try_from(&cli)?;

    debug!("CLI configuration: {config:?}");

    match handle_command(&cli, &config).await {
        Ok(_) => Ok(()),
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    }
}

async fn handle_command(
    cli: &Cli,
    config: &CliConfig,
) -> Result<()> {
    match &cli.command {
        Some(Commands::Interactive { history }) => interactive_mode(config, history).await,
        Some(Commands::Exec { args }) => execute_command(config, args).await,
        Some(Commands::Ping { count, interval }) => {
            ping_server(config, *count, Duration::from_millis(*interval)).await
        }
        Some(Commands::Info { section }) => get_server_info(config, section.as_deref()).await,
        Some(Commands::Monitor) => monitor_mode(config).await,
        Some(Commands::Benchmark {
            requests,
            clients,
            tests,
        }) => run_benchmark(config, *requests, *clients, tests).await,
        None => {
            if cli.args.is_empty() {
                interactive_mode(config, "~/.zumic_history").await
            } else {
                execute_command(config, &cli.args).await
            }
        }
    }
}

fn init_logging(
    verbose: bool,
    quiet: bool,
) -> Result<()> {
    use tracing_subscriber::{fmt, EnvFilter};

    let level = if quiet {
        "off"
    } else if verbose {
        "debug"
    } else {
        "error"
    };

    let filter = EnvFilter::new(level);

    fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_level(true)
        .try_init()
        .map_err(|e| anyhow::anyhow!("Failed to initialize logging: {e}"))?;

    Ok(())
}

fn print_banner() {
    println!("zumic-cli {}", env!("CARGO_PKG_VERSION"));
}

async fn interactive_mode(
    config: &CliConfig,
    _history_path: &str,
) -> Result<()> {
    println!("Interactive mode - placeholder");
    println!("Server: {}", config.server_addr);
    println!("For now, use: zumic-cli exec <command>");

    Ok(())
}

fn format_value_for_cli(v: &ZumicValue) -> String {
    match v {
        ZumicValue::Str(s) => String::from_utf8_lossy(s).to_string(),
        ZumicValue::Int(i) => i.to_string(),
        ZumicValue::Float(f) => f.to_string(),
        ZumicValue::Bool(b) => b.to_string(),
        ZumicValue::Null => "(nil)".to_string(),
        ZumicValue::Array(arr) => {
            let inner: Vec<String> = arr.iter().map(format_value_for_cli).collect();
            format!("[{}]", inner.join(", "))
        }
        ZumicValue::List(list) => {
            let items: Vec<String> = list
                .iter()
                .map(|s| String::from_utf8_lossy(s).to_string())
                .collect();
            format!("[{}]", items.join(", "))
        }
        ZumicValue::Set(set) => {
            let mut items: Vec<String> = set
                .iter()
                .map(|s| String::from_utf8_lossy(s).to_string())
                .collect();
            items.sort();
            format!("[{}]", items.join(", "))
        }
        ZumicValue::Bitmap(bmp) => String::from_utf8_lossy(bmp.as_bytes()).to_string(),
        ZumicValue::Hash(_) => "(hash)".to_string(),
        ZumicValue::ZSet { .. } => "(zset)".to_string(),
        ZumicValue::HyperLogLog(_) => "(hll)".to_string(),
        ZumicValue::SStream(_) => "(stream)".to_string(),
    }
}

fn format_value_raw(v: &ZumicValue) -> String {
    match v {
        ZumicValue::Str(s) => {
            let s_text = String::from_utf8_lossy(s);
            format!("+{s_text}\r\n")
        }
        ZumicValue::Int(i) => format!(":{i}\r\n"),
        ZumicValue::Float(f) => format!(",{f}\r\n"),
        ZumicValue::Bool(b) => format!("#{}\r\n", if *b { "t" } else { "f" }),
        ZumicValue::Null => "$-1\r\n".to_string(),
        ZumicValue::Array(arr) => {
            let mut out = format!("*{}\r\n", arr.len());
            for item in arr {
                match item {
                    ZumicValue::Str(s) => {
                        let s_text = String::from_utf8_lossy(s);
                        out.push_str(&format!("${}\r\n{}\r\n", s_text.len(), s_text));
                    }
                    ZumicValue::Int(i) => out.push_str(&format!(":{i}\r\n")),
                    ZumicValue::Float(f) => out.push_str(&format!(",{f}\r\n")),
                    ZumicValue::Null => out.push_str("$-1\r\n"),
                    other => {
                        let pretty = format_value_for_cli(other);
                        out.push_str(&format!("${}\r\n{}\r\n", pretty.len(), pretty));
                    }
                }
            }
            out
        }
        ZumicValue::List(list) => {
            let mut out = format!("*{}\r\n", list.len());
            for item in list.iter() {
                let s = String::from_utf8_lossy(item);
                out.push_str(&format!("${}\r\n{}\r\n", s.len(), s));
            }
            out
        }
        ZumicValue::Set(set) => {
            let mut items: Vec<String> = set
                .iter()
                .map(|b| String::from_utf8_lossy(b).to_string())
                .collect();
            items.sort();
            let mut out = format!("*{}\r\n", items.len());
            for s in items {
                out.push_str(&format!("${}\r\n{}\r\n", s.len(), s));
            }
            out
        }
        ZumicValue::Bitmap(bmp) => {
            let bytes = bmp.as_bytes();
            format!("${}\r\n{}\r\n", bytes.len(), String::from_utf8_lossy(bytes))
        }
        ZumicValue::Hash(_)
        | ZumicValue::ZSet { .. }
        | ZumicValue::HyperLogLog(_)
        | ZumicValue::SStream(_) => {
            let pretty = format_value_for_cli(v);
            format!("${}\r\n{}\r\n", pretty.len(), pretty)
        }
    }
}

fn to_json_value(v: &ZumicValue) -> serde_json::Value {
    match v {
        ZumicValue::Str(s) => json!(String::from_utf8_lossy(s).to_string()),
        ZumicValue::Int(i) => json!(i),
        ZumicValue::Float(f) => json!(f),
        ZumicValue::Bool(b) => json!(b),
        ZumicValue::Null => serde_json::Value::Null,
        ZumicValue::Array(arr) => serde_json::Value::Array(arr.iter().map(to_json_value).collect()),
        ZumicValue::List(list) => serde_json::Value::Array(
            list.iter()
                .map(|b| json!(String::from_utf8_lossy(b).to_string()))
                .collect(),
        ),
        ZumicValue::Set(set) => {
            let mut v: Vec<serde_json::Value> = set
                .iter()
                .map(|b| json!(String::from_utf8_lossy(b).to_string()))
                .collect();
            v.sort_by_key(|a| a.to_string());
            serde_json::Value::Array(v)
        }
        ZumicValue::Bitmap(bmp) => json!(String::from_utf8_lossy(bmp.as_bytes()).to_string()),
        ZumicValue::Hash(_)
        | ZumicValue::ZSet { .. }
        | ZumicValue::HyperLogLog(_)
        | ZumicValue::SStream(_) => {
            json!(format_value_for_cli(v))
        }
    }
}

async fn execute_command(
    config: &CliConfig,
    args: &[String],
) -> Result<()> {
    if args.is_empty() {
        anyhow::bail!("No command specified");
    }

    let mut client = ZumicClient::connect(config.server_addr, config.client_config.clone())
        .await
        .context("Failed to connect to the server")?;

    debug!("✓ Connected to {}", config.server_addr);

    let cmd = args[0].to_uppercase();

    match cmd.as_str() {
        "PING" => {
            let result = client.ping().await?;
            match config.output_format {
                OutputFormat::Pretty => {
                    if result {
                        println!("PONG");
                    } else {
                        println!("(nil)");
                    }
                }
                OutputFormat::Raw => {
                    if result {
                        print!("+PONG\r\n");
                    } else {
                        print!("$-1\r\n");
                    }
                }
                OutputFormat::Json => {
                    if result {
                        println!("{}", serde_json::to_string(&json!("PONG"))?);
                    } else {
                        println!("null");
                    }
                }
            }
        }
        "GET" => {
            if args.len() != 2 {
                anyhow::bail!("Usage: GET <key>");
            }
            match client.get(&args[1]).await? {
                Some(value) => match config.output_format {
                    OutputFormat::Pretty => println!("{}", format_value_for_cli(&value)),
                    OutputFormat::Raw => print!("{}", format_value_raw(&value)),
                    OutputFormat::Json => {
                        println!("{}", serde_json::to_string(&to_json_value(&value))?)
                    }
                },
                None => match config.output_format {
                    OutputFormat::Pretty => println!("(nil)"),
                    OutputFormat::Raw => print!("$-1\r\n"),
                    OutputFormat::Json => println!("null"),
                },
            }
        }
        "SET" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: SET <key> <value>");
            }
            let value = zumic::Value::Str(zumic::Sds::from_str(&args[2]));
            client.set(&args[1], value).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("OK"),
                OutputFormat::Raw => print!("+OK\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!("OK"))?),
            }
        }
        "DEL" => {
            if args.len() != 2 {
                anyhow::bail!("Usage: DEL <key>");
            }
            let deleted = client.del(&args[1]).await?;
            let n = if deleted { 1 } else { 0 };
            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "INCR" => {
            if args.len() != 2 {
                anyhow::bail!("Usage: INCR <key>");
            }
            let n = client.incr(&args[1]).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "INCRBY" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: INCRBY <key> <value>");
            }
            let value: i64 = args[2]
                .parse()
                .context("INCRBY: value must be an integer")?;
            let n = client.incrby(&args[1], value).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "DECR" => {
            if args.len() != 2 {
                anyhow::bail!("Usage: DECR <key>");
            }
            let n = client.decr(&args[1]).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "DECRBY" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: DECRBY <key> <value>");
            }
            let value: i64 = args[2]
                .parse()
                .context("DECRBY: value must be an integer")?;
            let n = client.decrby(&args[1], value).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "ECHO" => {
            if args.len() != 2 {
                anyhow::bail!("Usage: ECHO <message>");
            }

            let msg = client.echo(&args[1]).await?;

            match config.output_format {
                OutputFormat::Pretty => println!("{msg}"),
                OutputFormat::Raw => print!("${}\r\n{}\r\n", msg.len(), msg),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(msg))?),
            }
        }
        "MSET" => {
            if args.len() < 3 || !(args.len() - 1).is_multiple_of(2) {
                anyhow::bail!("Usage: MSET <key> <value> [key value ...]");
            }

            let mut entries = Vec::new();

            for pair in args[1..].chunks(2) {
                entries.push((
                    pair[0].clone(),
                    zumic::Value::Str(zumic::Sds::from_str(&pair[1])),
                ));
            }

            client.mset(entries).await?;

            match config.output_format {
                OutputFormat::Pretty => println!("OK"),
                OutputFormat::Raw => print!("+OK\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!("OK"))?),
            }
        }
        "MGET" => {
            if args.len() < 2 {
                anyhow::bail!("Usage: MGET <key> [key ...]");
            }

            let values = client.mget(args[1..].to_vec()).await?;

            match config.output_format {
                OutputFormat::Pretty => {
                    for v in values {
                        match v {
                            Some(v) => println!("{}", format_value_for_cli(&v)),
                            None => println!("(nil)"),
                        }
                    }
                }
                OutputFormat::Raw => {
                    print!("*{}\r\n", values.len());
                    for v in values {
                        match v {
                            Some(v) => print!("{}", format_value_raw(&v)),
                            None => print!("$-1\r\n"),
                        }
                    }
                }
                OutputFormat::Json => {
                    let json_values: Vec<_> = values
                        .iter()
                        .map(|v| {
                            v.as_ref()
                                .map(to_json_value)
                                .unwrap_or(serde_json::Value::Null)
                        })
                        .collect();
                    println!("{}", serde_json::to_string(&json_values)?);
                }
            }
        }
        "RENAME" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: RENAME <from> <to>");
            }

            client.rename(&args[1], &args[2]).await?;

            match config.output_format {
                OutputFormat::Pretty => println!("OK"),
                OutputFormat::Raw => print!("+OK\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!("OK"))?),
            }
        }
        "RENAMENX" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: RENAMENX <from> <to>");
            }

            let n = client.renamenx(&args[1], &args[2]).await?;
            let n = if n { 1 } else { 0 };

            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "SETNX" => {
            if args.len() != 3 {
                anyhow::bail!("Usage: SETNX <key> <value>");
            }

            let value = zumic::Value::Str(zumic::Sds::from_str(&args[2]));
            let n = client.setnx(&args[1], value).await?;
            let n = if n { 1 } else { 0 };

            match config.output_format {
                OutputFormat::Pretty => println!("{n}"),
                OutputFormat::Raw => print!(":{n}\r\n"),
                OutputFormat::Json => println!("{}", serde_json::to_string(&json!(n))?),
            }
        }
        "INFO" => {
            if args.len() > 2 {
                anyhow::bail!("Usage: INFO [section]");
            }
            let section = args.get(1).cloned();
            let value = client.info(section).await?;
            match config.output_format {
                OutputFormat::Pretty => println!("{}", format_value_for_cli(&value)),
                OutputFormat::Raw => print!("{}", format_value_raw(&value)),
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string(&to_json_value(&value))?)
                }
            }
        }
        "SLOWLOG" => {
            if args.len() < 2 {
                anyhow::bail!("Usage: SLOWLOG <GET|LEN|RESET> [count]");
            }

            let sub = args[1].to_ascii_lowercase();
            let count = if sub == "get" {
                if args.len() > 3 {
                    anyhow::bail!("Usage: SLOWLOG GET [count]");
                }

                args.get(2)
                    .map(|v| v.parse::<usize>())
                    .transpose()
                    .context("SLOWLOG GET count must be an integer")?
            } else {
                if args.len() != 2 {
                    anyhow::bail!("Usage: SLOWLOG <LEN|RESET>");
                }

                None
            };
            let value = client.slowlog(sub, count).await?;

            match config.output_format {
                OutputFormat::Pretty => println!("{}", format_value_for_cli(&value)),
                OutputFormat::Raw => print!("{}", format_value_raw(&value)),
                OutputFormat::Json => {
                    println!("{}", serde_json::to_string(&to_json_value(&value))?)
                }
            }
        }
        _ => {
            anyhow::bail!(
                "Unknown command: {cmd}. Supported: PING, ECHO, GET, SET, DEL, MSET, MGET, RENAME, RENAMENX, SETNX, INCR, INCRBY, DECR, DECRBY, INFO, SLOWLOG"
            );
        }
    }

    client.close().await?;

    Ok(())
}

async fn ping_server(
    config: &CliConfig,
    count: u32,
    interval: Duration,
) -> Result<()> {
    println!("PING {}", config.server_addr);
    println!();

    let mut client = ZumicClient::connect(config.server_addr, config.client_config.clone())
        .await
        .context("Failed to connect to the server")?;
    let mut successful = 0;
    let mut total_time = Duration::ZERO;

    for i in 1..=count {
        let start = std::time::Instant::now();

        match client.ping().await {
            Ok(true) => {
                let elapsed = start.elapsed();
                total_time += elapsed;
                successful += 1;
                println!("#{i}: PONG - time={:.2}ms", elapsed.as_secs_f64() * 1000.0);
            }
            Ok(false) => {
                println!("#{i}: Unexpected response");
            }
            Err(e) => {
                println!("#{i}: Error - {e}");
            }
        }

        if i < count {
            tokio::time::sleep(interval).await;
        }
    }

    println!();
    println!("--- Statistics ---");
    println!("Sent: {count}");
    println!("Successful: {successful}");
    println!("Lost: {}", count - successful);

    if successful > 0 {
        let avg_ms = (total_time.as_secs_f64() * 1000.0) / successful as f64;

        println!("Average time: {avg_ms:.2}ms");
    }

    client.close().await?;
    Ok(())
}

async fn get_server_info(
    config: &CliConfig,
    section: Option<&str>,
) -> Result<()> {
    println!("Info mode - placeholder");
    println!("Server: {}", config.server_addr);

    if let Some(sec) = section {
        println!("Section: {sec}");
    }

    println!();

    Ok(())
}

async fn monitor_mode(config: &CliConfig) -> Result<()> {
    println!("Monitor mode - placeholder");
    println!("Server: {}", config.server_addr);
    println!();

    Ok(())
}

async fn run_benchmark(
    config: &CliConfig,
    requests: usize,
    clients: usize,
    tests: &str,
) -> Result<()> {
    println!("Benchmark mode - placeholder");
    println!("Server: {}", config.server_addr);
    println!("Requests: {requests}, Clients: {clients}");
    println!("Commands being tested: {tests}");
    println!();

    Ok(())
}
