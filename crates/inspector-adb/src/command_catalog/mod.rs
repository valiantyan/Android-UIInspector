//! Declarative catalog of all official `adb --help` subcommands plus high-frequency
//! `adb shell` debugging subcommands, along with POSIX-aware raw command parsing and
//! destructive-command detection.

mod specs;
mod specs_device;

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdbCategory {
    GeneralServer,
    Networking,
    PortForwarding,
    AppPackage,
    FileTransfer,
    Diagnostics,
    DisplayInput,
    DeviceControl,
}

impl AdbCategory {
    pub const ALL: &'static [Self] = &[
        Self::GeneralServer,
        Self::Networking,
        Self::PortForwarding,
        Self::AppPackage,
        Self::FileTransfer,
        Self::Diagnostics,
        Self::DisplayInput,
        Self::DeviceControl,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GeneralServer => "常规与服务",
            Self::Networking => "连接与无线",
            Self::PortForwarding => "端口转发",
            Self::AppPackage => "应用与包管理",
            Self::FileTransfer => "文件传输",
            Self::Diagnostics => "调试与诊断",
            Self::DisplayInput => "显示与输入",
            Self::DeviceControl => "设备控制/安全",
        }
    }

    /// Concise 2-char bookmark tab label for the book-spine index rail.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::GeneralServer => "常规",
            Self::Networking => "无线",
            Self::PortForwarding => "端口",
            Self::AppPackage => "应用",
            Self::FileTransfer => "文件",
            Self::Diagnostics => "诊断",
            Self::DisplayInput => "显示",
            Self::DeviceControl => "控制",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetScope {
    /// Host-level command; never injects `-s <serial>`.
    Host,
    /// Requires or targets a device; injects `-s <serial>` when selected.
    Device,
    /// Works either globally or scoped to a selected device.
    OptionalDevice,
}

impl TargetScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Host => "Host",
            Self::Device => "Device",
            Self::OptionalDevice => "Host/Device",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DangerLevel {
    Safe,
    Caution,
    Destructive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutputMode {
    TextStream,
    /// Writes binary stdout directly to the local directory held in `param_key`.
    BinaryToFileParam {
        param_key: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Text,
    /// Auto-prefilled with the currently selected/connected Android package name.
    Package,
    Flag {
        flag: &'static str,
        default_on: bool,
    },
    Choice {
        options: &'static [&'static str],
        default: &'static str,
    },
    LocalFile {
        multi: bool,
    },
    LocalDir,
    RemotePath,
}

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub placeholder: &'static str,
    pub default_value: &'static str,
    pub required: bool,
    pub prefix_flag: Option<&'static str>,
    /// When true, emits this parameter before `base_args` (for ADB global flags like `--one-device`).
    pub before_base_args: bool,
    pub split_tokens: bool,
    pub omit_if_value: Option<&'static str>,
    pub kind: ParamKind,
}

#[derive(Debug, Clone, Copy)]
pub struct AdbCommandSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub category: AdbCategory,
    pub summary: &'static str,
    pub scope: TargetScope,
    pub danger: DangerLevel,
    pub refreshes_devices: bool,
    pub streaming_hint: bool,
    pub output_mode: CommandOutputMode,
    pub base_args: &'static [&'static str],
    pub params: &'static [ParamSpec],
}

impl AdbCommandSpec {
    /// Splits `"<cmd> · <中文简称>"` into `(command_token, chinese_label)`.
    pub fn split_title(&self) -> (&'static str, &'static str) {
        self.title.split_once(" · ").unwrap_or((self.title, ""))
    }
}

/// Curated daily high-frequency ADB commands shown on the default "常用" bookmark tab.
pub const FEATURED_COMMAND_IDS: &[&str] = &[
    "devices",
    "install",
    "am_start",
    "am_force_stop",
    "pm_clear",
    "logcat",
    "dumpsys",
    "screencap",
    "push",
    "connect",
];

static ALL_COMMANDS: LazyLock<Vec<AdbCommandSpec>> = LazyLock::new(|| {
    let mut all = Vec::with_capacity(specs::CORE_SPECS.len() + specs_device::DEVICE_SPECS.len());
    all.extend_from_slice(specs::CORE_SPECS);
    all.extend_from_slice(specs_device::DEVICE_SPECS);
    all
});

pub fn all_commands() -> &'static [AdbCommandSpec] {
    ALL_COMMANDS.as_slice()
}

pub fn featured_commands() -> Vec<&'static AdbCommandSpec> {
    FEATURED_COMMAND_IDS
        .iter()
        .filter_map(|id| find_command(id))
        .collect()
}

pub fn find_command(id: &str) -> Option<&'static AdbCommandSpec> {
    all_commands().iter().find(|c| c.id == id)
}

pub fn default_params_for(
    spec: &AdbCommandSpec,
    active_package: Option<&str>,
) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for p in spec.params {
        let val = match p.kind {
            ParamKind::Package => active_package.unwrap_or(p.default_value).to_string(),
            ParamKind::Flag { default_on, .. } => {
                if default_on {
                    "true".to_string()
                } else {
                    String::new()
                }
            }
            ParamKind::Choice { default, .. } => default.to_string(),
            _ => p.default_value.to_string(),
        };
        map.insert(p.key.to_string(), val);
    }
    map
}

/// Builds the full `adb` argument vector (excluding the `adb` executable itself) from a catalog spec.
pub fn build_command_args(
    spec: &AdbCommandSpec,
    values: &HashMap<String, String>,
    serial: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    match spec.scope {
        TargetScope::Host => {}
        TargetScope::Device | TargetScope::OptionalDevice => {
            if let Some(s) = serial.filter(|s| !s.trim().is_empty()) {
                args.push("-s".to_string());
                args.push(s.to_string());
            }
        }
    }

    let binary_param_key = match spec.output_mode {
        CommandOutputMode::BinaryToFileParam { param_key } => Some(param_key),
        CommandOutputMode::TextStream => None,
    };

    let mut pre_base_args = Vec::new();
    let mut post_base_args = Vec::new();

    for p in spec.params {
        let raw = values.get(p.key).map(String::as_str).unwrap_or("").trim();

        if binary_param_key == Some(p.key) {
            if p.required && raw.is_empty() {
                return Err(format!("请填写必填参数：{}", p.label));
            }
            continue;
        }

        let target = if p.before_base_args {
            &mut pre_base_args
        } else {
            &mut post_base_args
        };

        match p.kind {
            ParamKind::Flag { flag, .. } => {
                if raw == "true" || raw == "1" {
                    target.push(flag.to_string());
                }
            }
            _ => {
                if p.omit_if_value.is_some_and(|omit| omit == raw) {
                    continue;
                }
                if raw.is_empty() {
                    if p.required {
                        return Err(format!("请填写必填参数：{}", p.label));
                    }
                    continue;
                }
                if let Some(prefix) = p.prefix_flag {
                    target.push(prefix.to_string());
                }
                if p.split_tokens {
                    let tokens = split_shell_tokens(raw)?;
                    if tokens.is_empty() && p.required {
                        return Err(format!("请填写必填参数：{}", p.label));
                    }
                    target.extend(tokens);
                } else {
                    target.push(raw.to_string());
                }
            }
        }
    }

    args.extend(pre_base_args);
    args.extend(spec.base_args.iter().map(|s| (*s).to_string()));
    args.extend(post_base_args);

    Ok(args)
}

/// Splits a raw command string using POSIX single/double quotes and backslash escapes.
pub fn split_shell_tokens(input: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    if let Some(&next) = chars.peek()
                        && matches!(next, '"' | '\\' | '$' | '`')
                    {
                        cur.push(chars.next().unwrap());
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push(ch);
                }
            }
            Some(_) => unreachable!(),
            None => match ch {
                c if c.is_whitespace() => {
                    if in_token {
                        tokens.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                }
                '\'' | '"' => {
                    quote = Some(ch);
                    in_token = true;
                }
                '\\' => {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        cur.push('\\');
                    }
                }
                _ => {
                    in_token = true;
                    cur.push(ch);
                }
            },
        }
    }

    if let Some(q) = quote {
        return Err(format!("命令中存在未闭合的引号：{q}"));
    }
    if in_token {
        tokens.push(cur);
    }
    Ok(tokens)
}

const HOST_ONLY_SUBCOMMANDS: &[&str] = &[
    "devices",
    "version",
    "help",
    "connect",
    "disconnect",
    "pair",
    "start-server",
    "kill-server",
    "host-features",
    "mdns",
    "keygen",
];

fn has_explicit_transport_flag(tokens: &[String]) -> bool {
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "-s" | "-d" | "-e" | "-t") {
            return true;
        }
        if !tok.starts_with('-') {
            break;
        }
        if matches!(tok, "-H" | "-P" | "-L" | "--one-device") {
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

fn first_subcommand(tokens: &[String]) -> Option<&str> {
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "-s" | "-t" | "-H" | "-P" | "-L" | "--one-device") {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(tok);
    }
    None
}

/// Parses raw user input (with or without leading `adb`), automatically injecting `-s <serial>`
/// unless the user already specified a transport flag or invoked a host-only command.
pub fn parse_raw_adb_input(raw: &str, serial: Option<&str>) -> Result<Vec<String>, String> {
    let mut tokens = split_shell_tokens(raw.trim())?;
    if tokens.is_empty() {
        return Err("请输入要执行的 ADB 命令".to_string());
    }
    if tokens.first().is_some_and(|t| t == "adb" || t == "adb.exe") {
        tokens.remove(0);
    }
    if tokens.is_empty() {
        return Err("请在 adb 后输入子命令，例如 devices -l 或 shell getprop".to_string());
    }

    let is_host_only =
        first_subcommand(&tokens).is_some_and(|sub| HOST_ONLY_SUBCOMMANDS.contains(&sub));
    if !is_host_only
        && !has_explicit_transport_flag(&tokens)
        && let Some(s) = serial.filter(|s| !s.trim().is_empty())
    {
        let mut with_serial = Vec::with_capacity(tokens.len() + 2);
        with_serial.push("-s".to_string());
        with_serial.push(s.to_string());
        with_serial.extend(tokens);
        return Ok(with_serial);
    }
    Ok(tokens)
}

/// Returns true if a parsed `adb` argument vector represents a destructive command requiring
/// secondary confirmation.
pub fn is_raw_command_destructive(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        if matches!(tok, "-s" | "-t" | "-H" | "-P" | "-L" | "--one-device") {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    let rest = &args[i.min(args.len())..];
    let Some(sub) = rest.first().map(String::as_str) else {
        return false;
    };

    if matches!(
        sub,
        "reboot"
            | "kill-server"
            | "uninstall"
            | "root"
            | "remount"
            | "disable-verity"
            | "enable-verity"
            | "sideload"
            | "restore"
    ) {
        return true;
    }

    if sub == "shell" {
        let joined = rest[1..].join(" ").to_ascii_lowercase();
        let tokens: Vec<&str> = joined.split_whitespace().collect();
        if tokens.windows(2).any(|w| {
            matches!(
                w,
                ["pm", "clear"]
                    | ["pm", "uninstall"]
                    | ["pm", "disable-user"]
                    | ["pm", "disable"]
                    | ["cmd", "package"]
                    | ["svc", "power"]
            )
        }) {
            return true;
        }
        if tokens.contains(&"reboot") || tokens.contains(&"format") || tokens.contains(&"dd") {
            return true;
        }
        if tokens.contains(&"rm")
            && tokens
                .iter()
                .any(|t| t.starts_with('-') && (t.contains('r') || t.contains('f')))
        {
            return true;
        }
    }

    false
}

/// Returns true if executing this raw command should prompt the main app to rescan devices.
pub fn raw_command_refreshes_devices(args: &[String]) -> bool {
    first_subcommand(args).is_some_and(|sub| {
        matches!(
            sub,
            "connect"
                | "disconnect"
                | "pair"
                | "tcpip"
                | "usb"
                | "start-server"
                | "kill-server"
                | "reconnect"
                | "reboot"
                | "root"
                | "unroot"
                | "attach"
                | "detach"
        )
    })
}

/// Formats `adb` + args for display/copying with minimal single-quoting when needed.
pub fn format_command_preview(args: &[String]) -> String {
    let mut out = String::from("adb");
    for arg in args {
        out.push(' ');
        if arg.is_empty()
            || arg.chars().any(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '\'' | '"' | '$' | '`' | '|' | '&' | ';' | '<' | '>' | '(' | ')' | '*'
                    )
            })
        {
            out.push('\'');
            for ch in arg.chars() {
                if ch == '\'' {
                    out.push_str("'\\''");
                } else {
                    out.push(ch);
                }
            }
            out.push('\'');
        } else {
            out.push_str(arg);
        }
    }
    out
}

/// Strips leading `-s <serial>` from built args so users can copy or save device-agnostic raw args.
pub fn strip_leading_serial(args: &[String]) -> String {
    let slice = if args.len() >= 2 && args[0] == "-s" {
        &args[2..]
    } else {
        args
    };
    let preview = format_command_preview(slice);
    preview.strip_prefix("adb ").unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_has_unique_ids_and_covers_official_adb_subcommands() {
        let cmds = all_commands();
        assert!(
            cmds.len() >= 50,
            "expected >= 50 commands, got {}",
            cmds.len()
        );

        let mut ids = HashSet::new();
        for c in cmds {
            assert!(ids.insert(c.id), "duplicate command id: {}", c.id);
            assert!(!c.title.is_empty());
            assert!(!c.summary.is_empty());
        }

        for required_id in [
            "devices",
            "version",
            "help",
            "start_server",
            "kill_server",
            "reconnect",
            "connect",
            "disconnect",
            "pair",
            "tcpip",
            "usb",
            "mdns_check",
            "mdns_services",
            "usb_attach_detach",
            "forward",
            "forward_list",
            "forward_remove",
            "forward_remove_all",
            "reverse",
            "reverse_list",
            "reverse_remove",
            "reverse_remove_all",
            "install",
            "install_multiple",
            "install_multi_package",
            "uninstall",
            "push",
            "pull",
            "sync",
            "bugreport",
            "jdwp",
            "logcat",
            "backup",
            "restore",
            "get_state",
            "get_serialno",
            "get_devpath",
            "wait_for",
            "reboot",
            "root",
            "unroot",
            "remount",
            "verity",
            "sideload",
            "keygen",
            "emu",
            "shell_custom",
        ] {
            assert!(
                find_command(required_id).is_some(),
                "missing required command id: {required_id}"
            );
        }
    }

    #[test]
    fn build_command_args_injects_serial_only_for_non_host_commands() {
        let devices = find_command("devices").unwrap();
        let vals = default_params_for(devices, None);
        assert_eq!(
            build_command_args(devices, &vals, Some("SER123")).unwrap(),
            vec!["devices", "-l"]
        );

        let pm_clear = find_command("pm_clear").unwrap();
        let vals = default_params_for(pm_clear, Some("com.demo.shop"));
        assert_eq!(
            build_command_args(pm_clear, &vals, Some("SER123")).unwrap(),
            vec!["-s", "SER123", "shell", "pm", "clear", "com.demo.shop"]
        );

        let reboot = find_command("reboot").unwrap();
        let vals = default_params_for(reboot, None);
        assert_eq!(
            build_command_args(reboot, &vals, Some("SER123")).unwrap(),
            vec!["-s", "SER123", "reboot"]
        );

        // start-server --one-device must place the global flag BEFORE `start-server`
        let start_server = find_command("start_server").unwrap();
        let mut start_vals = default_params_for(start_server, None);
        assert_eq!(
            build_command_args(start_server, &start_vals, Some("SER123")).unwrap(),
            vec!["start-server"]
        );
        start_vals.insert("one_device".into(), "USB_SER_1".into());
        assert_eq!(
            build_command_args(start_server, &start_vals, Some("SER123")).unwrap(),
            vec!["--one-device", "USB_SER_1", "start-server"]
        );

        // logcat uses `-T 200` (not `-t 200`) so streaming works when `-d` is unchecked
        let logcat = find_command("logcat").unwrap();
        let mut logcat_vals = default_params_for(logcat, None);
        assert_eq!(
            build_command_args(logcat, &logcat_vals, Some("SER123")).unwrap(),
            vec![
                "-s",
                "SER123",
                "logcat",
                "-d",
                "-v",
                "threadtime",
                "-T",
                "200"
            ]
        );
        logcat_vals.insert("dump".into(), String::new());
        assert_eq!(
            build_command_args(logcat, &logcat_vals, Some("SER123")).unwrap(),
            vec!["-s", "SER123", "logcat", "-v", "threadtime", "-T", "200"]
        );
    }

    #[test]
    fn build_command_args_enforces_required_params() {
        let connect = find_command("connect").unwrap();
        let vals = default_params_for(connect, None);
        assert!(build_command_args(connect, &vals, None).is_err());
    }

    #[test]
    fn parse_raw_adb_input_handles_quotes_leading_adb_and_serial_rules() {
        assert_eq!(
            parse_raw_adb_input("adb shell \"echo 'hi there'\"", Some("ABC")).unwrap(),
            vec!["-s", "ABC", "shell", "echo 'hi there'"]
        );
        assert_eq!(
            parse_raw_adb_input("devices -l", Some("ABC")).unwrap(),
            vec!["devices", "-l"]
        );
        assert_eq!(
            parse_raw_adb_input("-s OTHER shell id", Some("ABC")).unwrap(),
            vec!["-s", "OTHER", "shell", "id"]
        );
        assert!(parse_raw_adb_input("shell \"unterminated", Some("ABC")).is_err());
    }

    #[test]
    fn detects_destructive_raw_commands_without_false_positives() {
        for danger_cmd in [
            "reboot",
            "reboot bootloader",
            "kill-server",
            "uninstall com.demo.app",
            "shell pm clear com.demo.app",
            "shell rm -rf /sdcard/tmp",
            "remount -R",
            "disable-verity",
            "sideload ota.zip",
        ] {
            let parsed = parse_raw_adb_input(danger_cmd, Some("DEV1")).unwrap();
            assert!(
                is_raw_command_destructive(&parsed),
                "expected destructive: {danger_cmd}"
            );
        }

        for safe_cmd in [
            "devices -l",
            "shell dumpsys activity top",
            "shell pm list packages -3",
            "shell getprop ro.build.version.sdk",
            "forward tcp:8080 tcp:8080",
        ] {
            let parsed = parse_raw_adb_input(safe_cmd, Some("DEV1")).unwrap();
            assert!(
                !is_raw_command_destructive(&parsed),
                "unexpected destructive flag for safe command: {safe_cmd}"
            );
        }
    }

    #[test]
    fn format_preview_and_strip_serial_preserve_quoting() {
        let args = vec![
            "-s".into(),
            "SER1".into(),
            "shell".into(),
            "echo hello world".into(),
        ];
        assert_eq!(
            format_command_preview(&args),
            "adb -s SER1 shell 'echo hello world'"
        );
        assert_eq!(strip_leading_serial(&args), "shell 'echo hello world'");
    }

    #[test]
    fn featured_commands_and_book_labels_are_valid_and_unique() {
        let featured = featured_commands();
        assert_eq!(featured.len(), FEATURED_COMMAND_IDS.len());
        let mut seen = HashSet::new();
        for spec in &featured {
            assert!(seen.insert(spec.id), "duplicate featured id: {}", spec.id);
        }
        assert_eq!(featured[0].id, "devices");

        for &cat in AdbCategory::ALL {
            assert!(!cat.short_label().is_empty());
            assert!(all_commands().iter().any(|c| c.category == cat));
        }

        for spec in all_commands() {
            let (cmd_tok, zh) = spec.split_title();
            assert!(!cmd_tok.is_empty(), "empty cmd token for {}", spec.id);
            assert!(
                !zh.is_empty(),
                "missing Chinese title split for {}",
                spec.id
            );
        }
    }
}
