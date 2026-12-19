//! Access control list (ACL) management and permission checking.
//!
//! Provides user-specific access rules for commands, keys, and Pub/Sub
//! channels. ACL rules can be parsed from configuration strings and applied
//! to individual users.
//!
//! Command permissions are represented by category flags and command
//! bitmasks. Key and channel permissions use compiled glob patterns, with
//! deny rules taking precedence over allow rules.

use std::{
    str::FromStr,
    sync::{Arc, LazyLock, RwLock},
};

use dashmap::DashMap;
use globset::{Glob, GlobSet, GlobSetBuilder};
use phf::phf_map;

use crate::error::auth::AclError;

/// Glob pattern that matches every possible key or channel.
static DEFAULT_GLOB: LazyLock<Glob> = LazyLock::new(|| Glob::new("*").unwrap());

bitflags::bitflags! {
    /// Bitmask of command categories used to group permissions.
    ///
    /// Categories can be combined to grant access to multiple groups of
    /// commands, such as `@read`, `@write`, and `@admin`.
    #[derive(Copy, Clone, Debug)]
    pub struct CmdCategory: u32 {
        /// Commands that perform read operations
        const READ = 1 << 0;

        /// Commands that perform write operations
        const WRITE = 1 << 1;

        /// Administrative commands
        const ADMIN = 1 << 2;
    }
}

/// Maps supported command names to their bitmask indices.
static COMMAND_INDEX: phf::Map<&'static str, usize> = phf_map! {
    "get" => 0,
    "set" => 1,
    "del" => 2,
    "flushall" => 3,
    // тут можно добавить в будущем остальные команды с уникальным индексом.
};

/// An ACL rule parsed from a configuration string.
#[derive(Debug)]
#[repr(u8)]
pub enum AclRule {
    /// Enable the user (`on`).
    On,

    /// Disable the user (`off`).
    Off,

    /// Add a password hash (`>hash`).
    PasswordHash(String),

    /// Allow all commands belonging to the specified categories.
    AllowCategory(CmdCategory),

    /// Deny all commands belonging to the specified categories.
    DenyCategory(CmdCategory),

    /// Allow a specific command by its command index.
    AllowCommand(usize),

    /// Deny a specific command by its command index.
    DenyCommand(usize),

    /// Add a glob pattern for allowed keys (`~pattern`).
    AllowKeyPattern(String),

    /// Add a glob pattern for denied keys (`-~pattern`).
    DenyKeyPattern(String),

    /// Add a glob pattern for allowed Pub/Sub channels (`&pattern`).
    AllowChannelPattern(String),

    /// Add a glob pattern for denied Pub/Sub channels (`-&pattern`).
    DenyChannelPattern(String),

    /// Indicate that the user does not require a password (`nopass`).
    NoPass,
}

/// Stores a user's ACL configuration and compiled permission patterns.
#[derive(Debug, Clone)]
pub struct AclUser {
    /// User name.
    pub username: String,

    /// Whether the user is enabled.
    pub enabled: bool,

    /// Password hashes accepted for authentication.
    ///
    /// Multiple hashes can be stored to support password rotation.
    pub password_hashes: Vec<String>,

    /// Command categories allowed for this user.
    pub allowed_categories: CmdCategory,

    /// Bitmask of individually allowed commands.
    pub allowed_commands: u128,

    /// Bitmask of individually denied commands.
    ///
    /// Denied commands take precedence over category and command allow rules.
    pub denied_commands: u128,

    /// Raw glob patterns for allowed keys.
    raw_key_patterns: Vec<Glob>,

    /// Raw glob patterns for denied keys.
    raw_deny_key_patterns: Vec<Glob>,

    /// Raw glob patterns for allowed Pub/Sub channels.
    raw_channel_patterns: Vec<Glob>,

    /// Raw glob patterns for denied Pub/Sub channels.
    raw_deny_channel_patterns: Vec<Glob>,

    /// Compiled set of allowed key patterns.
    pub key_patterns: GlobSet,

    /// Compiled set of denied key patterns.
    pub deny_key_patterns: GlobSet,

    /// Compiled set of allowed Pub/Sub channel patterns.
    pub channel_patterns: GlobSet,

    /// Compiled set of denied Pub/Sub channel patterns.
    pub deny_channel_patterns: GlobSet,
}

/// Manages ACL users and their access-control rules.
#[derive(Default, Debug)]
pub struct Acl {
    users: DashMap<String, Arc<RwLock<AclUser>>>,
}

impl AclUser {
    /// reates a new ACL user with the default permissions.
    ///
    /// # Errors
    ///
    /// - Returns an error if the default glob patterns cannot be compiled into
    ///   glob sets.
    pub fn new(username: &str) -> Result<Self, AclError> {
        let default_glob = DEFAULT_GLOB.clone();
        let mut u = AclUser {
            username: username.to_string(),
            enabled: true,
            password_hashes: Vec::new(),
            allowed_categories: CmdCategory::READ | CmdCategory::WRITE | CmdCategory::ADMIN,
            allowed_commands: 0,
            denied_commands: 0,
            raw_key_patterns: vec![default_glob.clone()],
            raw_deny_key_patterns: Vec::new(),
            raw_channel_patterns: vec![default_glob.clone()],
            raw_deny_channel_patterns: Vec::new(),
            key_patterns: GlobSet::empty(),
            deny_key_patterns: GlobSet::empty(),
            channel_patterns: GlobSet::empty(),
            deny_channel_patterns: GlobSet::empty(),
        };

        u.rebuild_all_patterns()?;
        u.rebuild_all_deny_patterns()?;

        Ok(u)
    }

    /// Builds a compiled glob set from the supplied patterns.
    ///
    /// # Errors
    ///
    /// - Returns an error if the glob set cannot be built.
    pub fn rebuild_globset(patterns: &[Glob]) -> Result<GlobSet, AclError> {
        let mut b = GlobSetBuilder::new();

        for g in patterns {
            b.add(g.clone());
        }

        b.build()
            .map_err(|_| AclError::InvalidAclRule("globset build".into()))
    }

    /// Rebuilds the compiled allow patterns for keys and channels.
    ///
    /// # Errors
    ///
    /// - Returns an error if either glob set cannot be built.
    pub fn rebuild_all_patterns(&mut self) -> Result<(), AclError> {
        self.key_patterns = Self::rebuild_globset(&self.raw_key_patterns)?;
        self.channel_patterns = Self::rebuild_globset(&self.raw_channel_patterns)?;

        Ok(())
    }

    /// Rebuilds the compiled deny patterns for keys and channels.
    ///
    /// # Errors
    ///
    /// - Returns an error if either glob set cannot be built.
    pub fn rebuild_all_deny_patterns(&mut self) -> Result<(), AclError> {
        self.deny_key_patterns = Self::rebuild_globset(&self.raw_deny_key_patterns)?;
        self.deny_channel_patterns = Self::rebuild_globset(&self.raw_deny_channel_patterns)?;

        Ok(())
    }

    /// Adds an allowed key pattern and rebuilds the compiled key pattern set.
    ///
    /// # Errors
    ///
    /// - Returns an error if `pat` is not a valid glob pattern or the updated
    ///   glob set cannot be built.
    pub fn allow_key_pattern(
        &mut self,
        pat: &str,
    ) -> Result<(), AclError> {
        let g = Glob::new(pat).map_err(|_| AclError::InvalidAclRule(pat.into()))?;

        self.raw_key_patterns.push(g);
        // Пересобираем только ключи:
        self.key_patterns = Self::rebuild_globset(&self.raw_key_patterns)?;

        Ok(())
    }

    /// Adds a denied key pattern and rebuilds the compiled deny pattern set.
    ///
    /// # Errors
    ///
    /// - Returns an error if `pat` is not a valid glob pattern or the updated
    ///   glob set cannot be built.
    pub fn deny_key_pattern(
        &mut self,
        pat: &str,
    ) -> Result<(), AclError> {
        let g = Glob::new(pat).map_err(|_| AclError::InvalidAclRule(pat.into()))?;

        self.raw_deny_key_patterns.push(g);
        // Пересобираем только deny-ключи:
        self.deny_key_patterns = Self::rebuild_globset(&self.raw_deny_key_patterns)?;

        Ok(())
    }

    /// Adds an allowed Pub/Sub channel pattern and rebuilds the compiled set.
    ///
    /// # Errors
    ///
    /// - Returns an error if `pat` is not a valid glob pattern or the updated
    ///   glob set cannot be built.
    pub fn allow_channel_pattern(
        &mut self,
        pat: &str,
    ) -> Result<(), AclError> {
        let g = Glob::new(pat).map_err(|_| AclError::InvalidAclRule(pat.into()))?;

        self.raw_channel_patterns.push(g);
        self.channel_patterns = Self::rebuild_globset(&self.raw_channel_patterns)?;

        Ok(())
    }

    /// Adds a denied Pub/Sub channel pattern and rebuilds the compiled set.
    ///
    /// # Errors
    ///
    /// - Returns an error if `pat` is not a valid glob pattern or the updated
    ///   glob set cannot be built.
    pub fn deny_channel_pattern(
        &mut self,
        pat: &str,
    ) -> Result<(), AclError> {
        let g = Glob::new(pat).map_err(|_| AclError::InvalidAclRule(pat.into()))?;

        self.raw_deny_channel_patterns.push(g);
        self.deny_channel_patterns = Self::rebuild_globset(&self.raw_deny_channel_patterns)?;

        Ok(())
    }

    /// Checks whether the user is allowed to execute a command.
    #[must_use]
    pub const fn check_idx(
        &self,
        category: CmdCategory,
        cmd_idx: Option<usize>,
    ) -> bool {
        if !self.enabled {
            return false;
        }

        if let Some(idx) = cmd_idx {
            let bit = 1u128 << idx;

            if self.denied_commands & bit != 0 {
                return false;
            }

            if self.allowed_categories.contains(category) {
                return true;
            }

            return self.allowed_commands & bit != 0;
        }

        // неизвестная команда — только по категории
        self.allowed_categories.contains(category)
    }

    /// Checks whether the user is allowed to access the specified key.
    #[must_use]
    pub fn check_key(
        &self,
        key: &str,
    ) -> bool {
        if !self.enabled {
            return false;
        }

        if self.deny_key_patterns.is_match(key) {
            return false;
        }

        if self.key_patterns.is_empty() {
            true
        } else {
            self.key_patterns.is_match(key)
        }
    }

    /// Checks whether the user is allowed to access the specified Pub/Sub
    /// channel.
    #[must_use]
    pub fn check_channel(
        &self,
        channel: &str,
    ) -> bool {
        if !self.enabled {
            return false;
        }

        if self.deny_channel_patterns.is_match(channel) {
            return false;
        }

        if self.channel_patterns.is_empty() {
            true
        } else {
            self.channel_patterns.is_match(channel)
        }
    }

    /// Resets all ACL rules while preserving the user's name.
    pub fn reset_rules(&mut self) {
        // Выключаем пользователя и чистим команды
        self.enabled = false;
        self.password_hashes.clear();
        self.allowed_categories = CmdCategory::empty();
        self.allowed_commands = 0;
        self.denied_commands = 0;
        // Очищаем все "сырые" паттерны
        self.raw_key_patterns.clear();
        self.raw_deny_key_patterns.clear();
        self.raw_channel_patterns.clear();
        self.raw_deny_channel_patterns.clear();

        // Мгновенно пересобираем пустые множества — теперь
        // key_patterns и channel_patterns пусты, и
        // check_key/check_channel всегда вернут false, пока
        // не добавятся новые паттерны.
        let _ = self.rebuild_all_patterns();
        let _ = self.rebuild_all_deny_patterns();
    }
}

impl Acl {
    /// Creates or replaces a user's ACL configuration.
    ///
    /// # Errors
    ///
    /// - Returns an error if a rule is invalid or a glob pattern cannot be
    ///   compiled.
    ///
    /// # Panics
    ///
    /// May panic if the user's lock is poisoned or if creation of a new user
    /// fails.
    pub fn acl_setuser(
        &self,
        username: &str,
        rules: &[&str],
    ) -> Result<(), AclError> {
        // Parse all rules before modifying the user's configuration.
        let parsed: Vec<AclRule> = rules.iter().map(|s| s.parse()).collect::<Result<_, _>>()?;

        let user_arc = self
            .users
            .entry(username.to_string())
            .or_insert_with(|| Arc::new(RwLock::new(AclUser::new(username).unwrap())))
            .clone();

        let mut user = user_arc.write().unwrap();

        // Preserve the username while replacing the existing rules.
        user.reset_rules();

        for rule in parsed {
            match rule {
                AclRule::On => user.enabled = true,
                AclRule::Off => user.enabled = false,
                AclRule::PasswordHash(h) => user.password_hashes.push(h),
                AclRule::AllowCategory(c) => user.allowed_categories |= c,
                AclRule::DenyCategory(c) => user.allowed_categories.remove(c),
                AclRule::AllowCommand(i) => user.allowed_commands |= 1u128 << i,
                AclRule::DenyCommand(i) => user.denied_commands |= 1u128 << i,
                AclRule::AllowKeyPattern(p) => user.allow_key_pattern(&p)?,
                AclRule::DenyKeyPattern(p) => user.deny_key_pattern(&p)?,
                AclRule::AllowChannelPattern(p) => user.allow_channel_pattern(&p)?,
                AclRule::DenyChannelPattern(p) => user.deny_channel_pattern(&p)?,
                AclRule::NoPass => {}
            }
        }

        // Rebuild all compiled pattern sets after applying the rules.
        user.rebuild_all_patterns()?;
        user.rebuild_all_deny_patterns()?;
        Ok(())
    }

    /// Returns a snapshot of the ACL user with the specified name.
    ///
    /// # Panics
    ///
    /// May panic if the user's lock is poisoned.
    #[must_use]
    pub fn acl_getuser(
        &self,
        username: &str,
    ) -> Option<AclUser> {
        self.users.get(username).map(|u| u.read().unwrap().clone())
    }

    /// Removes the ACL user with the specified name.
    ///
    /// # Errors
    ///
    /// - [`AclError::UserNotFound`] if no user with that name exists.
    pub fn acl_deluser(
        &self,
        username: &str,
    ) -> Result<(), AclError> {
        self.users
            .remove(username)
            .map(|_| ())
            .ok_or(AclError::UserNotFound)
    }

    /// Returns the names of all registered ACL users.
    #[must_use]
    pub fn acl_users(&self) -> Vec<String> {
        self.users.iter().map(|e| e.key().clone()).collect()
    }
}

/// Parses a command category name into its corresponding bitmask.
#[must_use]
pub fn parse_category(cat: &str) -> CmdCategory {
    match cat {
        "read" => CmdCategory::READ,
        "write" => CmdCategory::WRITE,
        "admin" => CmdCategory::ADMIN,
        _ => CmdCategory::empty(),
    }
}

/// Returns the bitmask index assigned to a command name.
#[must_use]
pub fn lookup_cmd_idx(cmd: &str) -> Option<usize> {
    // один раз приводим к to_ascii_lowercase, а в горящем пути уже usize
    let lower = cmd.to_ascii_lowercase();

    COMMAND_INDEX.get(lower.as_str()).copied()
}

impl FromStr for AclRule {
    type Err = AclError;

    /// Parses an ACL rule from its string representation.
    ///
    /// # Errors
    ///
    /// - [`AclError::InvalidAclRule`] if the input does not represent a
    ///   supported rule or refers to an unknown command.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "on" {
            return Ok(AclRule::On);
        }
        if s == "off" {
            return Ok(AclRule::Off);
        }
        if s == "nopass" {
            return Ok(AclRule::NoPass);
        }
        let (head, rest) = s.split_at(1);
        match head {
            ">" => Ok(AclRule::PasswordHash(rest.into())),
            "+" if rest.starts_with('@') => {
                let c = parse_category(&rest[1..]);
                Ok(AclRule::AllowCategory(c))
            }
            "+" => {
                let idx =
                    lookup_cmd_idx(rest).ok_or_else(|| AclError::InvalidAclRule(rest.into()))?;
                Ok(AclRule::AllowCommand(idx))
            }
            "-" if rest.starts_with('@') => {
                let c = parse_category(&rest[1..]);
                Ok(AclRule::DenyCategory(c))
            }
            "-" if rest.starts_with('~') => Ok(AclRule::DenyKeyPattern(rest[1..].into())),
            "-" if rest.starts_with('&') => Ok(AclRule::DenyChannelPattern(rest[1..].into())),
            "-" => {
                let idx =
                    lookup_cmd_idx(rest).ok_or_else(|| AclError::InvalidAclRule(rest.into()))?;
                Ok(AclRule::DenyCommand(idx))
            }
            "~" => Ok(AclRule::AllowKeyPattern(rest.into())),
            "&" => Ok(AclRule::AllowChannelPattern(rest.into())),
            _ => Err(AclError::InvalidAclRule(s.into())),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_user_allows_everything() {
        // AclUser::new создаёт пользователя с enabled = true,
        // разрешив все категории и установив шаблоны "*",
        // что позволяет доступ ко всему.
        let user = AclUser::new("u").unwrap();
        // категории.
        let cat_read = parse_category("read");
        let cat_write = parse_category("write");
        let cat_admin = parse_category("admin");

        assert!(user.check_idx(cat_read, lookup_cmd_idx("wharever")));
        assert!(user.check_idx(cat_write, lookup_cmd_idx("any")));
        assert!(user.check_idx(cat_admin, lookup_cmd_idx("config")));
        // команды: незнакомая команда idx == None — но по категориям всё
        // разрешено.
        assert!(user.check_idx(cat_read, lookup_cmd_idx("randomcmd")));
        assert!(user.check_idx(cat_write, lookup_cmd_idx("randomcmd")));
        assert!(user.check_idx(cat_admin, lookup_cmd_idx("randomcmd")));
        // ключи.
        assert!(user.check_key("kin"));
        assert!(user.check_key("za:za"));
        // каналы.
        assert!(user.check_channel("chan1"));
        assert!(user.check_channel("anything"));
    }

    #[test]
    fn setuser_read_and_individual_commands() {
        let acl = Acl::default();
        let rules = vec![
            "on",     // включаем пользователя
            "+@read", // разрешаем все команды категории read
            "+get",   // разрешаем команду get в любом случае
            "-del",   // запрещаем команду del
        ];

        acl.acl_setuser("anton", &rules).unwrap();

        let u = acl.acl_getuser("anton").unwrap();
        // парсим категории один раз
        let cat_read = parse_category("read");
        let cat_write = parse_category("write");

        // read-команды любые (lookup_cmd_idx("kin") == None → проверка по
        // категории)
        assert!(u.check_idx(cat_read, lookup_cmd_idx("kin")));
        // write-команды не из списка
        assert!(!u.check_idx(cat_write, lookup_cmd_idx("kin")));
        // но конкретно get разрешён
        assert!(u.check_idx(cat_write, lookup_cmd_idx("get")));
        // а del — запрещён
        assert!(!u.check_idx(cat_read, lookup_cmd_idx("del")));
        assert!(!u.check_idx(cat_write, lookup_cmd_idx("del")));
    }

    #[test]
    fn key_and_channel_patterns() {
        let acl = Acl::default();
        let rules = vec![
            "on",
            "~data:*", // разрешаем ключи, начинающиеся с "data:"
            "&chan?",  /* разрешаем каналы, соответствующие шаблону "chan?" (например, chan1,
                        * chanA) */
        ];

        acl.acl_setuser("anton", &rules).unwrap();

        let u = acl.acl_getuser("anton").unwrap();

        // ключи
        assert!(u.check_key("data:123"));
        assert!(u.check_key("data:"));
        assert!(!u.check_key("other:100"));
        // каналы
        assert!(u.check_channel("chan1"));
        assert!(u.check_channel("chanX"));
        assert!(!u.check_channel("channel"));
    }

    #[test]
    fn disabling_user_blocks_everything() {
        let acl = Acl::default();
        let rules = vec![
            "off",   // выключаем пользователя
            "+@all", // правило, которое сработало бы, если пользователь был включён
            "~*",    // универсальный шаблон для ключей
        ];

        acl.acl_setuser("anton", &rules).unwrap();

        let u = acl.acl_getuser("anton").unwrap();
        // Категории парсим один раз
        let cat_read = parse_category("read");

        // Пользователь выключен → любой вызов check_idx(false), check_key,
        // check_channel должен вернуть false
        assert!(!u.check_idx(cat_read, lookup_cmd_idx("get")));
        assert!(!u.check_key("any"));
        assert!(!u.check_channel("chan"));
    }

    #[test]
    fn removing_user_works() {
        let acl = Acl::default();

        acl.acl_setuser("anton", &["on", "+@read"]).unwrap();

        assert!(acl.acl_getuser("anton").is_some());

        acl.acl_deluser("anton").unwrap();

        assert!(acl.acl_getuser("anton").is_none());
    }

    #[test]
    fn unknown_rule_returns_error() {
        let acl = Acl::default();
        let err = acl.acl_setuser("anton", &["on", "kin=dzadza"]);

        assert!(matches!(err, Err(AclError::InvalidAclRule(_))));
    }

    #[test]
    fn test_create_user_and_check_defaults() {
        // Создаём нового пользователя и проверяем базовые поля
        let user = AclUser::new("anton").unwrap();

        assert_eq!(user.username, "anton");
        assert!(user.enabled);

        // Парсим категории один раз
        let cat_read = parse_category("read");
        let cat_write = parse_category("write");
        let cat_admin = parse_category("admin");
        // Известные команды должны иметь индексы
        let idx_get = lookup_cmd_idx("get").expect("get должно быть в COMMAND_INDEX");
        let idx_set = lookup_cmd_idx("set").expect("set должно быть в COMMAND_INDEX");

        // Проверяем разрешения по категориям и индексам
        assert!(user.check_idx(cat_read, Some(idx_get)));
        assert!(user.check_idx(cat_write, Some(idx_set)));
        // Команда "acl" не в COMMAND_INDEX → lookup_cmd_idx вернёт None,
        // но по категории admin доступ всё равно есть.
        assert_eq!(lookup_cmd_idx("acl"), None);
        assert!(user.check_idx(cat_admin, None));
        // Проверяем доступ к ключам и каналам по умолчанию
        assert!(user.check_key("anykey"));
        assert!(user.check_channel("anychannel"));
    }

    #[test]
    fn test_acl_overwrite_existing_user() {
        let acl = Acl::default();

        // Изначальные правила: read + get, ключи ~x*
        acl.acl_setuser("anton", &["on", "+@read", "+get", "~x*"])
            .unwrap();

        let u1 = acl.acl_getuser("anton").unwrap();
        let cat_read = parse_category("read");

        assert!(u1.check_idx(cat_read, lookup_cmd_idx("get")));
        assert!(u1.check_key("x42"));
        assert!(!u1.check_key("y42"));

        // Перезаписываем правила: write, снимаем +get, ключи ~y*
        acl.acl_setuser("anton", &["on", "+@write", "-get", "~y*"])
            .unwrap();

        let u2 = acl.acl_getuser("anton").unwrap();
        let cat_write = parse_category("write");

        // Теперь read-get запрещён:
        assert!(!u2.check_idx(cat_read, lookup_cmd_idx("get")));
        // А write-set разрешён:
        assert!(u2.check_idx(cat_write, lookup_cmd_idx("set")));
        // Новый паттерн ~y* работает, старый ~x* — уже нет
        assert!(u2.check_key("y99"));
        assert!(!u2.check_key("x99"));
    }

    #[test]
    fn test_acl_user_deletion_and_listing() {
        let acl = Acl::default();

        acl.acl_setuser("anton", &["on", "+@read"]).unwrap();
        acl.acl_setuser("boris", &["on", "+@write"]).unwrap();

        let users = acl.acl_users();

        assert!(users.contains(&"anton".to_string()));
        assert!(users.contains(&"boris".to_string()));

        acl.acl_deluser("anton").unwrap();

        let users = acl.acl_users();

        assert!(!users.contains(&"anton".to_string()));
        assert!(users.contains(&"boris".to_string()));
    }

    #[test]
    fn test_multiple_users() {
        let acl = Acl::default();

        // Устанавливаем разные правила для двух пользователей
        acl.acl_setuser("user1", &["on", "+@read", "~data:*"])
            .unwrap();
        acl.acl_setuser("user2", &["on", "+@write", "&chan?"])
            .unwrap();

        // Проверяем, что user1 имеет доступ к ключам, начинающимся с "data:"
        let user1 = acl.acl_getuser("user1").unwrap();

        assert!(user1.check_key("data:123"));
        assert!(!user1.check_key("other:100"));

        // Проверяем, что user2 имеет доступ к каналам, начинающимся с "chan"
        let user2 = acl.acl_getuser("user2").unwrap();

        assert!(user2.check_channel("chan1"));
        assert!(!user2.check_channel("channel"));
    }

    #[test]
    fn test_multiple_rules() {
        let acl = Acl::default();
        let rules = vec![
            "on",      // включаем пользователя
            "+@read",  // разрешаем все команды категории read
            "+get",    // разрешаем команду get в любом случае
            "-set",    // запрещаем команду set
            "~data:*", // разрешаем ключи, начинающиеся с "data:"
            "&chan?",  // разрешаем каналы, начинающиеся с "chan"
        ];

        acl.acl_setuser("user", &rules).unwrap();

        let u = acl.acl_getuser("user").unwrap();
        // Разбираем категории один раз
        let cat_read = parse_category("read");
        let cat_write = parse_category("write");

        // Проверяем команды через check_idx
        // Для "get" lookup_cmd_idx вернёт Some(idx)
        assert!(u.check_idx(cat_read, lookup_cmd_idx("get")));
        // Для "set" lookup_cmd_idx вернёт Some(idx), но мы его явно запретили
        assert!(!u.check_idx(cat_write, lookup_cmd_idx("set")));
        // Проверяем шаблоны ключей
        assert!(u.check_key("data:123"));
        assert!(!u.check_key("other:100"));
        // Проверяем шаблоны каналов
        assert!(u.check_channel("chan1"));
        assert!(!u.check_channel("channel"));
    }

    #[test]
    fn test_user_with_multiple_passwords() {
        let acl = Acl::default();
        let rules = vec![
            "on", ">hash1", // хэш пароля 1
            ">hash2", // хэш пароля 2
        ];

        acl.acl_setuser("user", &rules).unwrap();

        let u = acl.acl_getuser("user").unwrap();

        // Проверяем, что пароли добавлены
        assert_eq!(u.password_hashes.len(), 2);
        assert!(u.password_hashes.contains(&"hash1".to_string()));
        assert!(u.password_hashes.contains(&"hash2".to_string()));
    }

    #[test]
    fn test_acl_deluser_removes_user() {
        let acl = Acl::default();

        acl.acl_setuser("user", &["on", "+@read"]).unwrap();
        // Удаляем пользователя
        acl.acl_deluser("user").unwrap();

        // Проверяем, что пользователь больше не существует
        assert!(acl.acl_getuser("user").is_none());
    }

    #[test]
    fn lazy_key_rebuild_once() {
        let mut user = AclUser::new("u").unwrap();

        // изначально key_patterns = "*"
        // добавим два новых шаблона.
        user.allow_key_pattern("kin").unwrap();
        user.allow_key_pattern("dzadza").unwrap();

        // первый вызов check_key должен пересобрать паттерн
        assert!(user.check_key("kin123"));
        // dirty_key сбросился, второй вызов тоже должен работать без паники
        assert!(user.check_key("dzadza456"));
    }

    #[test]
    fn lazy_channel_rebuild_once() {
        let mut user = AclUser::new("u").unwrap();

        user.allow_channel_pattern("chan").unwrap();
        user.allow_channel_pattern("topic").unwrap();

        // первый вызов пересобирает
        assert!(user.check_channel("chanXYZ"));
        // второй уже без паники.
        assert!(user.check_channel("topic123"));
    }

    #[test]
    fn test_reset_rules_behavior() {
        let mut user = AclUser::new("u").unwrap();

        // Задаём несколько правил вручную:
        user.allow_key_pattern("kin*").unwrap();
        user.allow_channel_pattern("dzadza*").unwrap();
        user.password_hashes.push("h".into());

        // Разрешаем команду "get" через битовую маску:
        let idx = lookup_cmd_idx("get").expect("get должно быть в карте");

        user.allowed_commands |= 1u128 << idx;
        // Сбрасываем все правила
        user.reset_rules();

        // После reset всё должно быть запрещено:
        let cat_read = parse_category("read");

        assert!(!user.check_idx(cat_read, lookup_cmd_idx("something")));
        assert!(!user.check_key("kin123"));
        assert!(!user.check_channel("dzadzaXYZ"));
    }

    #[test]
    fn test_duplicate_patterns_no_panic() {
        let mut user = AclUser::new("u").unwrap();

        // дважды один и тот же шаблон.
        user.allow_key_pattern("kin*").unwrap();
        user.allow_key_pattern("kin*").unwrap();

        assert!(user.check_key("kinABC"));

        // аналогично для каналов.
        user.allow_channel_pattern("kinchan*").unwrap();
        user.allow_channel_pattern("kinchan*").unwrap();

        assert!(user.check_channel("kinchan123"));
    }

    #[test]
    fn test_invalid_glob_returns_err_and_state_unchanged() {
        let mut user = AclUser::new("u").unwrap();

        // невалидный паттерн.
        assert!(user.allow_key_pattern("**[invalid").is_err());
        // старый шаблон "*" должен остаться.
        assert!(user.check_key("anything"));
    }

    #[test]
    fn test_allow_and_deny_pattern_priority_key() {
        let mut user = AclUser::new("u").unwrap();

        user.allow_key_pattern("kin*").unwrap();
        user.deny_key_pattern("kindzadza*").unwrap();

        // foo123 — разрешено
        assert!(user.check_key("kin123"));
        // foobarXYZ — сначала deny, значит запрещено
        assert!(!user.check_key("kindzadzaXYZ"));
    }

    #[test]
    fn test_allow_and_deny_pattern_priority_channel() {
        let mut user = AclUser::new("u").unwrap();

        user.reset_rules();
        // после reset_rules пользователь выключен, нужно снова включить
        user.enabled = true;
        user.allow_channel_pattern("chan*").unwrap();
        user.deny_channel_pattern("chanbad*").unwrap();

        assert!(user.check_channel("chanGood"));
        assert!(!user.check_channel("chanbad123"));
    }
}
