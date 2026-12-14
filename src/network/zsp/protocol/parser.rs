//! Parsing of raw ZSP frames into commands.

use crate::{
    zsp::{command::Command as ZSPCommand, zsp_types::ZspFrame, PubSubMessage},
    AuthCommand, DecrByCommand, DecrCommand, DelCommand, EchoCommand, GetCommand, IncrByCommand,
    IncrCommand, InfoCommand, MGetCommand, MSetCommand, ParseError, PingCommand, RenameCommand,
    RenameNxCommand, Sds, SetCommand, SetNxCommand, SlowLogCommand, SlowLogSubcommand,
    StoreCommand, Value,
};

/// [`RawCommand`] → [`ExeCommand`]
trait IntoExecutable {
    fn into_executable(self) -> Result<StoreCommand, ParseError>;
}

#[allow(clippy::match_same_arms)]
impl IntoExecutable for ZSPCommand {
    fn into_executable(self) -> Result<StoreCommand, ParseError> {
        match self {
            ZSPCommand::Set { key, value } => Ok(StoreCommand::Set(SetCommand { key, value })),
            ZSPCommand::Get { key } => Ok(StoreCommand::Get(GetCommand { key })),
            ZSPCommand::Del { key } => Ok(StoreCommand::Del(DelCommand { key })),
            ZSPCommand::Incr { key } => Ok(StoreCommand::Incr(IncrCommand { key })),
            ZSPCommand::IncrBy { key, value } => Ok(StoreCommand::Incrby(IncrByCommand {
                key,
                increment: value,
            })),
            ZSPCommand::Decr { key } => Ok(StoreCommand::Decr(DecrCommand { key })),
            ZSPCommand::DecrBy { key, value } => Ok(StoreCommand::Decrby(DecrByCommand {
                key,
                decrement: value,
            })),
            ZSPCommand::MSet { entries } => Ok(StoreCommand::MSet(MSetCommand { entries })),
            ZSPCommand::MGet { keys } => Ok(StoreCommand::MGet(MGetCommand { keys })),
            ZSPCommand::SetNx { key, value } => {
                Ok(StoreCommand::SetNx(SetNxCommand { key, value }))
            }
            ZSPCommand::Rename { from, to } => Ok(StoreCommand::Rename(RenameCommand { from, to })),
            ZSPCommand::RenameNx { from, to } => {
                Ok(StoreCommand::Renamenx(RenameNxCommand { from, to }))
            }
            ZSPCommand::Auth { user, pass } => Ok(StoreCommand::Auth(AuthCommand {
                user: user.unwrap(),
                pass,
            })),
            ZSPCommand::Info { section } => Ok(StoreCommand::Info(InfoCommand { section })),
            ZSPCommand::SlowLog { subcommand, count } => {
                let subcommand = match subcommand.as_str() {
                    "get" => SlowLogSubcommand::Get(count),
                    "len" => SlowLogSubcommand::Len,
                    "reset" => SlowLogSubcommand::Reset,
                    _ => return Err(ParseError::UnknownCommand),
                };

                Ok(StoreCommand::SlowLog(SlowLogCommand { subcommand }))
            }

            // Pub/Sub placeholders.
            ZSPCommand::Publish { .. } => Err(ParseError::UnknownCommand),
            ZSPCommand::Subscribe { .. } => Err(ParseError::UnknownCommand),
            ZSPCommand::Unsubscribe { .. } => Err(ParseError::UnknownCommand),

            ZSPCommand::Ping { message } => Ok(StoreCommand::Ping(PingCommand { message })),
            ZSPCommand::Echo(msg) => Ok(StoreCommand::Echo(EchoCommand { message: msg })),
        }
    }
}

/// Main entry point: parsing a frame and converting it into an
/// executable command.
///
/// # Errors
pub fn parse_command(frame: ZspFrame) -> Result<StoreCommand, ParseError> {
    let raw_cmd = parse_raw_command(frame)?;
    raw_cmd.into_executable()
}

/// Intermediate step: [`ZspFrame`] → [`RawCommand`]
fn parse_raw_command(frame: ZspFrame) -> Result<ZSPCommand, ParseError> {
    match frame {
        ZspFrame::Array(items) if !items.is_empty() => {
            // RESP3: commands may arrive as SimpleString or BulkString.
            let cmd_str = match &items[0] {
                ZspFrame::SimpleString(cmd) => cmd.to_string(),
                ZspFrame::BulkString(Some(bytes)) => {
                    String::from_utf8(bytes.clone()).map_err(|_| ParseError::InvalidUtf8)?
                }
                _ => return Err(ParseError::CommandMustBeString),
            };

            parse_from_str_command(&cmd_str, &items)
        }
        _ => Err(ParseError::ExpectedArray),
    }
}

#[allow(clippy::too_many_lines)]
/// Parsing command string and arguments from [`ZspFrame`] array →
/// [`RawCommand`]
fn parse_from_str_command(
    cmd: &str,
    items: &[ZspFrame],
) -> Result<ZSPCommand, ParseError> {
    match cmd.to_ascii_lowercase().as_str() {
        "ping" => {
            if items.len() > 2 {
                return Err(ParseError::WrongArgCount("PING", 1));
            }

            let message = match items.get(1) {
                Some(frame) => Some(parse_key(frame, "PING")?),
                None => None,
            };

            Ok(ZSPCommand::Ping { message })
        }
        "echo" => {
            if items.len() != 2 {
                return Err(ParseError::WrongArgCount("ECHO", 1));
            }

            let message = parse_key(&items[1], "ECHO")?;

            Ok(ZSPCommand::Echo(message))
        }
        "set" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("SET", 2));
            }

            let key = parse_key(&items[1], "SET")?;
            let value = parse_value(&items[2], "SET")?;

            Ok(ZSPCommand::Set { key, value })
        }
        "get" => {
            if items.len() != 2 {
                return Err(ParseError::WrongArgCount("GET", 1));
            }

            let key = parse_key(&items[1], "GET")?;

            Ok(ZSPCommand::Get { key })
        }
        "del" => {
            if items.len() != 2 {
                return Err(ParseError::WrongArgCount("DEL", 1));
            }

            let key = parse_key(&items[1], "DEL")?;

            Ok(ZSPCommand::Del { key })
        }
        "incr" => {
            if items.len() != 2 {
                return Err(ParseError::WrongArgCount("INCR", 1));
            }
            let key = parse_key(&items[1], "INCR")?;

            Ok(ZSPCommand::Incr { key })
        }
        "incrby" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("INCRBY", 2));
            }

            let key = parse_key(&items[1], "INCRBY")?;
            let value = match &items[2] {
                ZspFrame::Integer(n) => *n,
                ZspFrame::SimpleString(s) => s
                    .parse::<i64>()
                    .map_err(|_| ParseError::InvalidValueType("INCRBY"))?,
                ZspFrame::BulkString(Some(b)) => String::from_utf8(b.clone())
                    .map_err(|_| ParseError::InvalidUtf8)?
                    .parse::<i64>()
                    .map_err(|_| ParseError::InvalidValueType("INCRBY"))?,
                _ => return Err(ParseError::InvalidValueType("INCRBY")),
            };

            Ok(ZSPCommand::IncrBy { key, value })
        }
        "decr" => {
            if items.len() != 2 {
                return Err(ParseError::WrongArgCount("DECR", 1));
            }

            let key = parse_key(&items[1], "DECR")?;

            Ok(ZSPCommand::Decr { key })
        }
        "decrby" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("DECRBY", 2));
            }
            let key = parse_key(&items[1], "DECRBY")?;
            let value = match &items[2] {
                ZspFrame::Integer(n) => *n,
                ZspFrame::SimpleString(s) => s
                    .parse::<i64>()
                    .map_err(|_| ParseError::InvalidValueType("DECRBY"))?,
                ZspFrame::BulkString(Some(b)) => String::from_utf8(b.clone())
                    .map_err(|_| ParseError::InvalidUtf8)?
                    .parse::<i64>()
                    .map_err(|_| ParseError::InvalidValueType("DECRBY"))?,
                _ => return Err(ParseError::InvalidValueType("DECRBY")),
            };

            Ok(ZSPCommand::DecrBy { key, value })
        }
        "mset" => {
            if items.len() < 3 || items.len().is_multiple_of(2) {
                return Err(ParseError::MSetWrongArgCount);
            }

            let mut parsed = Vec::new();

            for pair in items[1..].chunks(2) {
                let key = parse_key(&pair[0], "MSET")?;
                let value = parse_value(&pair[1], "MSET")?;
                parsed.push((key, value));
            }

            Ok(ZSPCommand::MSet { entries: parsed })
        }
        "mget" => {
            if items.len() < 2 {
                return Err(ParseError::WrongArgCount("MGET", 1));
            }

            let keys = items[1..]
                .iter()
                .map(|f| parse_key(f, "MGET"))
                .collect::<Result<_, _>>()?;
            Ok(ZSPCommand::MGet { keys })
        }
        "setnx" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("SETNX", 2));
            }

            let key = parse_key(&items[1], "SETNX")?;
            let value = parse_value(&items[2], "SETNX")?;
            Ok(ZSPCommand::SetNx { key, value })
        }
        "rename" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("RENAME", 2));
            }

            let from = parse_key(&items[1], "RENAME")?;
            let to = parse_key(&items[2], "RENAME")?;
            Ok(ZSPCommand::Rename { from, to })
        }
        "renamenx" => {
            if items.len() != 3 {
                return Err(ParseError::WrongArgCount("RENAMENX", 2));
            }

            let from = parse_key(&items[1], "RENAMENX")?;
            let to = parse_key(&items[2], "RENAMENX")?;
            Ok(ZSPCommand::RenameNx { from, to })
        }
        "auth" => {
            // AUTH <password> or AUTH <user> <password>.
            match items.len() {
                2 => {
                    let pass = parse_key(&items[1], "AUTH")?;
                    Ok(ZSPCommand::Auth { user: None, pass })
                }
                3 => {
                    let user = parse_key(&items[1], "AUTH")?;
                    let pass = parse_key(&items[2], "AUTH")?;
                    Ok(ZSPCommand::Auth {
                        user: Some(user),
                        pass,
                    })
                }
                _ => Err(ParseError::WrongArgCount("AUTH", 1)),
            }
        }
        "info" => {
            let section = match items.get(1) {
                Some(frame) => Some(parse_key(frame, "INFO")?),
                None => None,
            };

            if items.len() > 2 {
                return Err(ParseError::WrongArgCount("INFO", 1));
            }

            Ok(ZSPCommand::Info { section })
        }
        "slowlog" => {
            let subcommand = parse_key(
                items
                    .get(1)
                    .ok_or(ParseError::WrongArgCount("SLOWLOG", 1))?,
                "SLOWLOG",
            )?
            .to_ascii_lowercase();

            let count = match (subcommand.as_str(), items.get(2)) {
                ("get", Some(frame)) => Some(parse_usize(frame, "SLOWLOG")?),
                ("get" | "len" | "reset", None) => None,
                ("len" | "reset", Some(_)) => {
                    return Err(ParseError::WrongArgCount("SLOWLOG", 1));
                }
                _ => return Err(ParseError::UnknownCommand),
            };

            if items.len() > 3 {
                return Err(ParseError::WrongArgCount("SLOWLOG", 2));
            }

            Ok(ZSPCommand::SlowLog { subcommand, count })
        }
        "subscribe" => {
            if items.len() < 2 {
                return Err(ParseError::WrongArgCount("SUBSCRIBE", 1));
            }

            let channels = items[1..]
                .iter()
                .map(|f| parse_key(f, "SUBSCRIBE"))
                .collect::<Result<Vec<_>, _>>()?;

            Ok(ZSPCommand::Subscribe { channels })
        }
        "unsubscribe" => {
            if items.len() < 2 {
                return Err(ParseError::WrongArgCount("UNSUBSCRIBE", 1));
            }

            let channels = items[1..]
                .iter()
                .map(|f| parse_key(f, "UNSUBSCRIBE"))
                .collect::<Result<Vec<_>, _>>()?;

            Ok(ZSPCommand::Unsubscribe { channels })
        }
        "publish" => {
            if items.len() < 3 {
                return Err(ParseError::WrongArgCount("PUBLISH", 2));
            }

            let channel = parse_key(&items[1], "PUBLISH")?;

            let message = if items.len() == 3 {
                // Legacy format: assume bytes
                parse_pubsub_message_legacy(&items[2])?
            } else if items.len() >= 4 {
                // Enhanced format
                let message_type = parse_key(&items[2], "PUBLISH")?;
                match message_type.to_uppercase().as_str() {
                    "BYTES" => {
                        let data = parse_binary_data(&items[3], "PUBLISH")?;
                        PubSubMessage::Bytes(data)
                    }
                    "STRING" => {
                        let s = parse_string_data(&items[3], "PUBLISH")?;
                        PubSubMessage::String(s)
                    }
                    "JSON" => {
                        let json_str = parse_string_data(&items[3], "PUBLISH")?;
                        let json_value = serde_json::from_str(&json_str)
                            .map_err(|_| ParseError::InvalidValueType("PUBLISH JSON"))?;
                        PubSubMessage::Json(json_value)
                    }
                    "SERIALIZED" => {
                        if items.len() < 5 {
                            return Err(ParseError::WrongArgCount("PUBLISH SERIALIZED", 4));
                        }
                        let content_type = parse_key(&items[3], "PUBLISH")?;
                        let data = parse_binary_data(&items[4], "PUBLISH")?;
                        PubSubMessage::Serialized { data, content_type }
                    }
                    _ => return Err(ParseError::InvalidValueType("PUBLISH")),
                }
            } else {
                return Err(ParseError::WrongArgCount("PUBLISH", 2));
            };

            Ok(ZSPCommand::Publish { channel, message })
        }
        _ => Err(ParseError::UnknownCommand),
    }
}

fn parse_pubsub_message_legacy(frame: &ZspFrame) -> Result<PubSubMessage, ParseError> {
    match frame {
        ZspFrame::BulkString(Some(data)) => Ok(PubSubMessage::Bytes(data.clone())),
        ZspFrame::SimpleString(s) => Ok(PubSubMessage::String(s.to_string())),
        _ => Err(ParseError::InvalidValueType("PUBLISH")),
    }
}

fn parse_binary_data(
    frame: &ZspFrame,
    cmd: &'static str,
) -> Result<Vec<u8>, ParseError> {
    match frame {
        ZspFrame::BulkString(Some(data)) => Ok(data.clone()),
        ZspFrame::SimpleString(s) => Ok(s.as_bytes().to_vec()),
        _ => Err(ParseError::InvalidValueType(cmd)),
    }
}

fn parse_string_data(
    frame: &ZspFrame,
    cmd: &'static str,
) -> Result<String, ParseError> {
    match frame {
        ZspFrame::SimpleString(s) => Ok(s.to_string()),
        ZspFrame::BulkString(Some(data)) => {
            String::from_utf8(data.clone()).map_err(|_| ParseError::InvalidUtf8)
        }
        _ => Err(ParseError::InvalidValueType(cmd)),
    }
}

fn parse_usize(
    frame: &ZspFrame,
    cmd: &'static str,
) -> Result<usize, ParseError> {
    let parsed = match frame {
        ZspFrame::Integer(n) => u64::try_from(*n).map_err(|_| ParseError::InvalidValueType(cmd))?,
        ZspFrame::SimpleString(s) => s
            .parse::<u64>()
            .map_err(|_| ParseError::InvalidValueType(cmd))?,
        ZspFrame::BulkString(Some(bytes)) => String::from_utf8(bytes.clone())
            .map_err(|_| ParseError::InvalidUtf8)?
            .parse::<u64>()
            .map_err(|_| ParseError::InvalidValueType(cmd))?,
        _ => return Err(ParseError::InvalidValueType(cmd)),
    };

    usize::try_from(parsed).map_err(|_| ParseError::InvalidValueType(cmd))
}

fn parse_key(
    frame: &ZspFrame,
    cmd: &'static str,
) -> Result<String, ParseError> {
    match frame {
        ZspFrame::SimpleString(s) => Ok(s.to_string()),
        ZspFrame::BulkString(Some(bytes)) => {
            String::from_utf8(bytes.clone()).map_err(|_| ParseError::KeyNotUtf8(cmd))
        }
        _ => Err(ParseError::InvalidKey(cmd)),
    }
}

fn parse_value(
    frame: &ZspFrame,
    cmd: &'static str,
) -> Result<Value, ParseError> {
    match frame {
        ZspFrame::SimpleString(s) => Ok(Value::Str(Sds::from_str(s))),
        ZspFrame::BulkString(Some(bytes)) => Ok(Value::Str(Sds::from_vec(bytes.clone()))),
        ZspFrame::Integer(n) => Ok(Value::Int(*n)),
        ZspFrame::Float(f) => Ok(Value::Float(*f)),
        ZspFrame::Bool(b) => Ok(Value::Bool(*b)),
        ZspFrame::Null => Ok(Value::Null),
        _ => Err(ParseError::InvalidValueType(cmd)),
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[test]
    fn test_parse_set_command() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SET")),
            ZspFrame::SimpleString(Cow::Borrowed("anton")),
            ZspFrame::SimpleString(Cow::Borrowed("hisvalue")),
        ]);

        let set_cmd = parse_command(frame).unwrap();

        match set_cmd {
            StoreCommand::Set(set) => {
                assert_eq!(set.key, "anton");
                assert_eq!(set.value, Value::Str(Sds::from_str("hisvalue")));
            }
            _ => panic!("Expected SetCommand"),
        }
    }

    #[test]
    fn test_parse_get_command_with_binary_key() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::BulkString(Some(b"GET".to_vec())),
            ZspFrame::BulkString(Some(b"anton".to_vec())),
        ]);

        let get_cmd = parse_command(frame).unwrap();

        match get_cmd {
            StoreCommand::Get(get) => {
                assert_eq!(get.key, "anton");
            }
            _ => panic!("Expected GetCommand"),
        }
    }

    #[test]
    fn test_parse_del_command_with_simple_key() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("DEL")),
            ZspFrame::SimpleString(Cow::Borrowed("anton")),
        ]);

        let del_cmd = parse_command(frame).unwrap();

        match del_cmd {
            StoreCommand::Del(del) => {
                assert_eq!(del.key, "anton");
            }
            _ => panic!("Expected DelCommand"),
        }
    }

    #[test]
    fn test_parse_set_command_with_int_value() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SET")),
            ZspFrame::SimpleString(Cow::Borrowed("count")),
            ZspFrame::Integer(42),
        ]);

        let set_cmd = parse_command(frame).unwrap();

        match set_cmd {
            StoreCommand::Set(set) => {
                assert_eq!(set.key, "count");
                assert_eq!(set.value, Value::Int(42));
            }
            _ => panic!("Expected SetCommand with Int value"),
        }
    }

    #[test]
    fn test_unknown_command() {
        let frame = ZspFrame::Array(vec![ZspFrame::SimpleString(Cow::Borrowed("KIN"))]);

        let err = parse_command(frame).unwrap_err();
        assert_eq!(err.to_string(), "Unknown command");
    }

    #[test]
    fn test_get_command_with_too_many_args() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("GET")),
            ZspFrame::SimpleString(Cow::Borrowed("anton")),
            ZspFrame::SimpleString(Cow::Borrowed("hisvalue")),
        ]);

        let err = parse_command(frame).unwrap_err();
        assert_eq!(err.to_string(), "GET requires 1 argument(s)");
    }

    #[test]
    fn test_set_command_with_invalid_key_type() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SET")),
            ZspFrame::Integer(123),
            ZspFrame::SimpleString(Cow::Borrowed("value")),
        ]);

        let err = parse_command(frame).unwrap_err();
        assert_eq!(err.to_string(), "SET: invalid key");
    }

    #[test]
    fn test_command_not_array() {
        let frame = ZspFrame::SimpleString(Cow::Borrowed("SET"));
        let err = parse_command(frame).unwrap_err();
        assert_eq!(err.to_string(), "Expected array for command");
    }

    #[test]
    fn test_command_array_empty() {
        let frame = ZspFrame::Array(vec![]);
        let err = parse_command(frame).unwrap_err();
        assert_eq!(err.to_string(), "Expected array for command");
    }

    #[test]
    fn test_parse_set_with_float() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::BulkString(Some(b"SET".to_vec())),
            ZspFrame::BulkString(Some(b"price".to_vec())),
            ZspFrame::Float(19.99),
        ]);

        let set_cmd = parse_command(frame).unwrap();

        match set_cmd {
            StoreCommand::Set(set) => {
                assert_eq!(set.key, "price");
                assert_eq!(set.value, Value::Float(19.99));
            }
            _ => panic!("Expected SetCommand"),
        }
    }

    #[test]
    fn test_parse_set_with_bool() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SET")),
            ZspFrame::SimpleString(Cow::Borrowed("active")),
            ZspFrame::Bool(true),
        ]);

        let set_cmd = parse_command(frame).unwrap();

        match set_cmd {
            StoreCommand::Set(set) => {
                assert_eq!(set.key, "active");
                assert_eq!(set.value, Value::Bool(true));
            }
            _ => panic!("Expected SetCommand"),
        }
    }

    #[test]
    fn test_parse_info_without_section() {
        let frame = ZspFrame::Array(vec![ZspFrame::SimpleString(Cow::Borrowed("INFO"))]);

        let cmd = parse_command(frame).unwrap();

        match cmd {
            StoreCommand::Info(info) => assert!(info.section.is_none()),
            _ => panic!("Expected InfoCommand"),
        }
    }

    #[test]
    fn test_parse_info_with_section() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("INFO")),
            ZspFrame::SimpleString(Cow::Borrowed("stats")),
        ]);

        let cmd = parse_command(frame).unwrap();

        match cmd {
            StoreCommand::Info(info) => assert_eq!(info.section.as_deref(), Some("stats")),
            _ => panic!("Expected InfoCommand"),
        }
    }

    #[test]
    fn test_parse_slowlog_get_with_count() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SLOWLOG")),
            ZspFrame::SimpleString(Cow::Borrowed("GET")),
            ZspFrame::Integer(5),
        ]);

        let cmd = parse_command(frame).unwrap();

        match cmd {
            StoreCommand::SlowLog(slow) => match slow.subcommand {
                SlowLogSubcommand::Get(count) => assert_eq!(count, Some(5)),
                _ => panic!("Expected SLOWLOG GET"),
            },
            _ => panic!("Expected SlowLogCommand"),
        }
    }

    #[test]
    fn test_parse_slowlog_len_and_reset() {
        for name in ["LEN", "RESET"] {
            let frame = ZspFrame::Array(vec![
                ZspFrame::SimpleString(Cow::Borrowed("SLOWLOG")),
                ZspFrame::SimpleString(Cow::Borrowed(name)),
            ]);

            let cmd = parse_command(frame).unwrap();

            match cmd {
                StoreCommand::SlowLog(slow) => match (name, slow.subcommand) {
                    ("LEN", SlowLogSubcommand::Len) | ("RESET", SlowLogSubcommand::Reset) => {}
                    _ => panic!("Unexpected SLOWLOG subcommand for {name}"),
                },
                _ => panic!("Expected SlowLogCommand"),
            }
        }
    }

    #[test]
    fn test_parse_slowlog_unknown_subcommand() {
        let frame = ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("SLOWLOG")),
            ZspFrame::SimpleString(Cow::Borrowed("NOPE")),
        ]);

        assert!(matches!(
            parse_command(frame),
            Err(ParseError::UnknownCommand)
        ));
    }
}
