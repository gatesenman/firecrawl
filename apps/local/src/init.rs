//! `firecrawl-local init`: add Firecrawl Local to every AI coding tool on this
//! machine in one command.
//!
//! Each tool keeps its MCP servers in its own config file. This finds the
//! ones that exist, backs each up, and adds a `firecrawl-local` entry that
//! runs `firecrawl-local mcp`. Nothing else in the file is touched, including
//! a pre-existing hosted `firecrawl` server.

use std::{
  ffi::OsStr,
  fs,
  path::{Path, PathBuf},
};

use serde_json::{json, Map, Value};

/// MCP server key written by `init`. Distinct from the hosted Firecrawl MCP
/// key (`firecrawl`) so installing the local server does not replace it.
pub const SERVER_NAME: &str = "firecrawl-local";

pub struct InitOptions {
  /// Limit to these tools (names as in `targets()`); empty means every tool found.
  pub only: Vec<String>,
  /// Print what would change and write nothing.
  pub dry_run: bool,
  /// Replace an existing `firecrawl-local` entry that differs from the one
  /// this command would write. Without this, a differing entry is left alone.
  pub replace: bool,
  /// Home directory to look in. Tests point this at a temp directory.
  pub home: PathBuf,
  /// Path to this binary, written into each config.
  pub binary: PathBuf,
}

enum Kind {
  /// JSON file with a top-level object of servers under `key`.
  Json { key: &'static str },
  /// Codex's TOML file with `[mcp_servers.<name>]` tables.
  CodexToml,
}

struct Target {
  name: &'static str,
  label: &'static str,
  /// Path relative to the home directory.
  config: &'static str,
  /// Directory whose existence means the tool is installed.
  marker: &'static str,
  kind: Kind,
}

fn targets() -> Vec<Target> {
  vec![
    Target {
      name: "claude-code",
      label: "Claude Code",
      config: ".claude.json",
      marker: ".claude",
      kind: Kind::Json { key: "mcpServers" },
    },
    Target {
      name: "claude-desktop",
      label: "Claude desktop",
      config: "Library/Application Support/Claude/claude_desktop_config.json",
      marker: "Library/Application Support/Claude",
      kind: Kind::Json { key: "mcpServers" },
    },
    Target {
      name: "cursor",
      label: "Cursor",
      config: ".cursor/mcp.json",
      marker: ".cursor",
      kind: Kind::Json { key: "mcpServers" },
    },
    Target {
      name: "windsurf",
      label: "Windsurf",
      config: ".codeium/windsurf/mcp_config.json",
      marker: ".codeium/windsurf",
      kind: Kind::Json { key: "mcpServers" },
    },
    Target {
      name: "gemini",
      label: "Gemini CLI",
      config: ".gemini/settings.json",
      marker: ".gemini",
      kind: Kind::Json { key: "mcpServers" },
    },
    Target {
      name: "codex",
      label: "Codex",
      config: ".codex/config.toml",
      marker: ".codex",
      kind: Kind::CodexToml,
    },
  ]
}

pub fn target_names() -> Vec<&'static str> {
  targets().iter().map(|t| t.name).collect()
}

/// Resolve the user's home directory from environment values.
///
/// Windows does not set `HOME`; the profile directory is in `USERPROFILE`.
/// Empty values are treated as unset. If both `HOME` and `USERPROFILE` are
/// missing, `HOMEDRIVE` and `HOMEPATH` are joined (the usual Windows
/// fallback). This avoids `std::env::home_dir()`, which is deprecated on
/// the project's current Rust toolchain.
pub fn home_dir_from_env(
  home: Option<&OsStr>,
  userprofile: Option<&OsStr>,
  homedrive: Option<&OsStr>,
  homepath: Option<&OsStr>,
) -> Option<PathBuf> {
  if let Some(value) = nonempty_os(home) {
    return Some(PathBuf::from(value));
  }
  if let Some(value) = nonempty_os(userprofile) {
    return Some(PathBuf::from(value));
  }
  match (nonempty_os(homedrive), nonempty_os(homepath)) {
    (Some(drive), Some(path)) => {
      let mut combined = drive.to_os_string();
      combined.push(path);
      Some(PathBuf::from(combined))
    }
    _ => None,
  }
}

fn nonempty_os(value: Option<&OsStr>) -> Option<&OsStr> {
  value.filter(|v| !v.is_empty())
}

/// Resolve the home directory for `init`: `HOME`, then `USERPROFILE`, then
/// `HOMEDRIVE` + `HOMEPATH`.
pub fn resolve_home_dir() -> Option<PathBuf> {
  home_dir_from_env(
    std::env::var_os("HOME").as_deref(),
    std::env::var_os("USERPROFILE").as_deref(),
    std::env::var_os("HOMEDRIVE").as_deref(),
    std::env::var_os("HOMEPATH").as_deref(),
  )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
  Added,
  Updated,
  AlreadySet,
  /// An existing `firecrawl-local` entry differs and `--replace` was not given.
  NeedsReplace,
}

struct Merge {
  text: String,
  outcome: Outcome,
  /// Pretty-printed existing `firecrawl-local` entry, when one was present
  /// and differed from what this command would write.
  previous: Option<String>,
  /// A sibling `firecrawl` server was present and left unchanged.
  left_firecrawl_untouched: bool,
}

fn backup(path: &Path) -> Result<(), String> {
  if path.exists() {
    let mut bak = path.as_os_str().to_owned();
    bak.push(".firecrawl-bak");
    fs::copy(path, PathBuf::from(bak))
      .map_err(|e| format!("could not back up {}: {e}", path.display()))?;
  }
  Ok(())
}

fn server_entry(binary: &Path) -> Value {
  json!({ "command": binary.to_string_lossy(), "args": ["mcp"] })
}

fn pretty_json(value: &Value) -> String {
  serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn has_json_firecrawl(servers: &Map<String, Value>) -> bool {
  servers.contains_key("firecrawl")
}

/// True when Codex's config has a `[mcp_servers.firecrawl]` table, and not
/// merely `[mcp_servers.firecrawl-local]` or another longer name.
fn has_codex_firecrawl_table(text: &str) -> bool {
  text.contains("[mcp_servers.firecrawl]")
}

/// Merge the server entry into a JSON config, keeping every other key and
/// the file's key order.
fn merge_json(
  existing: Option<&str>,
  key: &str,
  binary: &Path,
  replace: bool,
) -> Result<Merge, String> {
  let mut root: Value = match existing {
    Some(text) if !text.trim().is_empty() => serde_json::from_str(text)
      .map_err(|e| format!("the file is not valid JSON ({e}); left untouched"))?,
    _ => Value::Object(Map::new()),
  };
  let obj = root
    .as_object_mut()
    .ok_or_else(|| "the file's top level is not a JSON object; left untouched".to_string())?;
  let servers = obj
    .entry(key.to_string())
    .or_insert_with(|| Value::Object(Map::new()));
  let servers = servers
    .as_object_mut()
    .ok_or_else(|| format!("'{key}' is not an object; left untouched"))?;
  let left_firecrawl_untouched = has_json_firecrawl(servers);
  let entry = server_entry(binary);
  let (outcome, previous) = match servers.get(SERVER_NAME) {
    Some(current) if *current == entry => (Outcome::AlreadySet, None),
    Some(current) => {
      let previous = Some(pretty_json(current));
      if replace {
        (Outcome::Updated, previous)
      } else {
        (Outcome::NeedsReplace, previous)
      }
    }
    None => (Outcome::Added, None),
  };
  if outcome == Outcome::NeedsReplace || outcome == Outcome::AlreadySet {
    return Ok(Merge {
      text: existing.unwrap_or("").to_string(),
      outcome,
      previous,
      left_firecrawl_untouched,
    });
  }
  servers.insert(SERVER_NAME.to_string(), entry);
  let mut text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
  text.push('\n');
  Ok(Merge {
    text,
    outcome,
    previous,
    left_firecrawl_untouched,
  })
}

fn toml_string(s: &str) -> String {
  format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn codex_header() -> String {
  format!("[mcp_servers.{SERVER_NAME}]")
}

fn local_codex_block(binary: &Path) -> String {
  format!(
    "{}\ncommand = {}\nargs = [\"mcp\"]\n",
    codex_header(),
    toml_string(&binary.to_string_lossy())
  )
}

/// Add or replace the `[mcp_servers.firecrawl-local]` table in Codex's
/// config, leaving the rest of the file byte-for-byte as it was.
fn merge_codex_toml(existing: Option<&str>, binary: &Path, replace: bool) -> Merge {
  let block = local_codex_block(binary);
  let text = existing.unwrap_or("");
  let left_firecrawl_untouched = has_codex_firecrawl_table(text);
  let header = codex_header();
  match text.find(&header) {
    Some(start) => {
      // The table runs until the next table header or the end of the file.
      let after = &text[start + header.len()..];
      let end = after
        .match_indices("\n[")
        .next()
        .map(|(i, _)| start + header.len() + i + 1)
        .unwrap_or(text.len());
      let current = &text[start..end];
      if current.trim_end() == block.trim_end() {
        return Merge {
          text: text.to_string(),
          outcome: Outcome::AlreadySet,
          previous: None,
          left_firecrawl_untouched,
        };
      }
      let previous = Some(current.trim_end().to_string());
      if !replace {
        return Merge {
          text: text.to_string(),
          outcome: Outcome::NeedsReplace,
          previous,
          left_firecrawl_untouched,
        };
      }
      let mut out = String::with_capacity(text.len() + block.len());
      out.push_str(&text[..start]);
      out.push_str(&block);
      if end < text.len() {
        out.push('\n');
      }
      out.push_str(&text[end..]);
      Merge {
        text: out,
        outcome: Outcome::Updated,
        previous,
        left_firecrawl_untouched,
      }
    }
    None => {
      let mut out = text.to_string();
      if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
      }
      if !out.is_empty() {
        out.push('\n');
      }
      out.push_str(&block);
      Merge {
        text: out,
        outcome: Outcome::Added,
        previous: None,
        left_firecrawl_untouched,
      }
    }
  }
}

fn push_previous(lines: &mut Vec<String>, previous: Option<&str>) {
  let Some(previous) = previous else {
    return;
  };
  lines.push(format!(
    "    existing \"{SERVER_NAME}\" entry that would be replaced:"
  ));
  for line in previous.trim_end().lines() {
    lines.push(format!("    {line}"));
  }
}

fn push_left_firecrawl(lines: &mut Vec<String>, left: bool) {
  if left {
    lines.push("    left existing \"firecrawl\" server unchanged".to_string());
  }
}

pub struct Report {
  pub lines: Vec<String>,
  pub configured: usize,
}

pub fn run(opts: &InitOptions) -> Report {
  let mut lines = Vec::new();
  let mut configured = 0usize;
  for target in targets() {
    if !opts.only.is_empty() && !opts.only.iter().any(|o| o == target.name) {
      continue;
    }
    let explicitly_asked = opts.only.iter().any(|o| o == target.name);
    if !explicitly_asked && !opts.home.join(target.marker).exists() {
      continue;
    }
    let path = opts.home.join(target.config);
    let existing = fs::read_to_string(&path).ok();
    let merged = match &target.kind {
      Kind::Json { key } => merge_json(existing.as_deref(), key, &opts.binary, opts.replace),
      Kind::CodexToml => Ok(merge_codex_toml(
        existing.as_deref(),
        &opts.binary,
        opts.replace,
      )),
    };
    match merged {
      Err(e) => lines.push(format!(
        "  {}: skipped, {e} ({})",
        target.label,
        path.display()
      )),
      Ok(Merge {
        outcome: Outcome::AlreadySet,
        left_firecrawl_untouched,
        ..
      }) => {
        configured += 1;
        lines.push(format!("  {}: already set up", target.label));
        push_left_firecrawl(&mut lines, left_firecrawl_untouched);
      }
      Ok(Merge {
        outcome: Outcome::NeedsReplace,
        previous,
        left_firecrawl_untouched,
        ..
      }) => {
        let verb = if opts.dry_run {
          "would skip"
        } else {
          "skipped"
        };
        lines.push(format!(
          "  {}: {verb}, existing \"{SERVER_NAME}\" server differs; re-run with --replace to overwrite ({})",
          target.label,
          path.display()
        ));
        push_previous(&mut lines, previous.as_deref());
        push_left_firecrawl(&mut lines, left_firecrawl_untouched);
      }
      Ok(Merge {
        text,
        outcome,
        previous,
        left_firecrawl_untouched,
      }) => {
        let verb = if outcome == Outcome::Added {
          "added"
        } else {
          "updated"
        };
        if opts.dry_run {
          lines.push(format!(
            "  {}: would be {verb} in {}",
            target.label,
            path.display()
          ));
          push_previous(&mut lines, previous.as_deref());
          push_left_firecrawl(&mut lines, left_firecrawl_untouched);
          continue;
        }
        let write = || -> Result<(), String> {
          if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
          }
          backup(&path)?;
          fs::write(&path, &text).map_err(|e| e.to_string())
        };
        match write() {
          Ok(()) => {
            configured += 1;
            lines.push(format!("  {}: {verb} ({})", target.label, path.display()));
            push_left_firecrawl(&mut lines, left_firecrawl_untouched);
          }
          Err(e) => lines.push(format!(
            "  {}: could not write {} ({e})",
            target.label,
            path.display()
          )),
        }
      }
    }
  }
  Report { lines, configured }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::ffi::OsString;

  fn bin() -> PathBuf {
    PathBuf::from("/usr/local/bin/firecrawl-local")
  }

  fn opts(home: PathBuf, dry_run: bool, replace: bool) -> InitOptions {
    InitOptions {
      only: Vec::new(),
      dry_run,
      replace,
      home,
      binary: bin(),
    }
  }

  #[test]
  fn home_dir_prefers_home() {
    let home = OsString::from("/home/alex");
    let profile = OsString::from(r"C:\Users\alex");
    let drive = OsString::from("C:");
    let path = OsString::from(r"\Users\other");
    let got = home_dir_from_env(
      Some(home.as_os_str()),
      Some(profile.as_os_str()),
      Some(drive.as_os_str()),
      Some(path.as_os_str()),
    );
    assert_eq!(got.as_deref(), Some(Path::new("/home/alex")));
  }

  #[test]
  fn home_dir_falls_back_to_userprofile_when_home_missing_or_empty() {
    let profile = OsString::from(r"C:\Users\alex");
    let from_unset = home_dir_from_env(None, Some(profile.as_os_str()), None, None);
    assert_eq!(from_unset.as_deref(), Some(Path::new(r"C:\Users\alex")));

    let empty = OsString::from("");
    let from_empty = home_dir_from_env(
      Some(empty.as_os_str()),
      Some(profile.as_os_str()),
      None,
      None,
    );
    assert_eq!(from_empty.as_deref(), Some(Path::new(r"C:\Users\alex")));
  }

  #[test]
  fn home_dir_joins_homedrive_and_homepath_when_others_are_empty() {
    let empty = OsString::from("");
    let drive = OsString::from("C:");
    let path = OsString::from(r"\Users\alex");
    let got = home_dir_from_env(
      None,
      Some(empty.as_os_str()),
      Some(drive.as_os_str()),
      Some(path.as_os_str()),
    );
    assert_eq!(got.as_deref(), Some(Path::new(r"C:\Users\alex")));
    assert_eq!(home_dir_from_env(None, None, None, None), None);
    assert_eq!(
      home_dir_from_env(None, None, Some(drive.as_os_str()), None),
      None
    );
  }

  #[test]
  fn json_merge_keeps_other_servers_and_keys() {
    let existing = r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#;
    let merged = merge_json(Some(existing), "mcpServers", &bin(), false).unwrap();
    assert_eq!(merged.outcome, Outcome::Added);
    assert!(!merged.left_firecrawl_untouched);
    let v: Value = serde_json::from_str(&merged.text).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["mcpServers"]["other"]["command"], "x");
    assert_eq!(v["mcpServers"][SERVER_NAME]["args"][0], "mcp");
    assert!(v["mcpServers"].get("firecrawl").is_none());
    // Key order is preserved: theme still comes first.
    assert!(merged.text.find("theme").unwrap() < merged.text.find("mcpServers").unwrap());

    let again = merge_json(Some(&merged.text), "mcpServers", &bin(), false).unwrap();
    assert_eq!(again.outcome, Outcome::AlreadySet);
  }

  #[test]
  fn json_merge_leaves_existing_firecrawl_server_alone() {
    let existing = r#"{
      "mcpServers": {
        "firecrawl": {
          "command": "npx",
          "args": ["-y", "firecrawl-mcp"],
          "env": { "FIRECRAWL_API_KEY": "fc-secret" }
        }
      }
    }"#;
    let merged = merge_json(Some(existing), "mcpServers", &bin(), false).unwrap();
    assert_eq!(merged.outcome, Outcome::Added);
    assert!(merged.left_firecrawl_untouched);
    let v: Value = serde_json::from_str(&merged.text).unwrap();
    assert_eq!(v["mcpServers"]["firecrawl"]["command"], "npx");
    assert_eq!(
      v["mcpServers"]["firecrawl"]["env"]["FIRECRAWL_API_KEY"],
      "fc-secret"
    );
    assert_eq!(
      v["mcpServers"][SERVER_NAME]["command"],
      "/usr/local/bin/firecrawl-local"
    );
  }

  #[test]
  fn json_merge_refuses_differing_entry_without_replace() {
    let existing = r#"{"mcpServers":{"firecrawl-local":{"command":"/old/path","args":["mcp"]}}}"#;
    let merged = merge_json(Some(existing), "mcpServers", &bin(), false).unwrap();
    assert_eq!(merged.outcome, Outcome::NeedsReplace);
    assert!(merged.previous.as_deref().unwrap().contains("/old/path"));
    // The merge text stays at the original contents so a caller cannot
    // accidentally write a rewrite when replace was refused.
    let v: Value = serde_json::from_str(&merged.text).unwrap();
    assert_eq!(v["mcpServers"]["firecrawl-local"]["command"], "/old/path");

    let replaced = merge_json(Some(existing), "mcpServers", &bin(), true).unwrap();
    assert_eq!(replaced.outcome, Outcome::Updated);
    assert!(replaced.previous.as_deref().unwrap().contains("/old/path"));
    let v: Value = serde_json::from_str(&replaced.text).unwrap();
    assert_eq!(
      v["mcpServers"][SERVER_NAME]["command"],
      "/usr/local/bin/firecrawl-local"
    );
    assert!(!replaced.text.contains("/old/path"));
  }

  #[test]
  fn json_merge_refuses_broken_files() {
    assert!(merge_json(Some("{not json"), "mcpServers", &bin(), false).is_err());
    assert!(merge_json(Some("[]"), "mcpServers", &bin(), false).is_err());
  }

  #[test]
  fn codex_toml_append_and_replace() {
    let existing = "model = \"gpt\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
    let merged = merge_codex_toml(Some(existing), &bin(), false);
    assert_eq!(merged.outcome, Outcome::Added);
    assert!(merged.text.starts_with(existing));
    assert!(merged.text.contains(
      "[mcp_servers.firecrawl-local]\ncommand = \"/usr/local/bin/firecrawl-local\"\nargs = [\"mcp\"]"
    ));
    assert!(!merged.left_firecrawl_untouched);

    let again = merge_codex_toml(Some(&merged.text), &bin(), false);
    assert_eq!(again.outcome, Outcome::AlreadySet);
    assert_eq!(again.text, merged.text);
  }

  #[test]
  fn codex_toml_leaves_hosted_firecrawl_and_refuses_without_replace() {
    let existing = "[mcp_servers.firecrawl]\ncommand = \"npx\"\nargs = [\"-y\", \"firecrawl-mcp\"]\n\n[mcp_servers.other]\ncommand = \"x\"\n";
    let added = merge_codex_toml(Some(existing), &bin(), false);
    assert_eq!(added.outcome, Outcome::Added);
    assert!(added.left_firecrawl_untouched);
    assert!(added
      .text
      .contains("[mcp_servers.firecrawl]\ncommand = \"npx\""));
    assert!(added.text.contains("[mcp_servers.firecrawl-local]"));

    let old = "[mcp_servers.firecrawl-local]\ncommand = \"/old/path\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
    let refused = merge_codex_toml(Some(old), &bin(), false);
    assert_eq!(refused.outcome, Outcome::NeedsReplace);
    assert_eq!(refused.text, old);
    assert!(refused.previous.as_deref().unwrap().contains("/old/path"));

    let replaced = merge_codex_toml(Some(old), &bin(), true);
    assert_eq!(replaced.outcome, Outcome::Updated);
    assert!(replaced.text.contains("/usr/local/bin/firecrawl-local"));
    assert!(!replaced.text.contains("/old/path"));
    assert!(replaced
      .text
      .contains("[mcp_servers.other]\ncommand = \"x\""));
    assert!(replaced.previous.as_deref().unwrap().contains("/old/path"));
  }

  #[test]
  fn run_only_touches_installed_tools_and_backs_up() {
    let home = std::env::temp_dir().join(format!("fc-init-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(
      home.join(".cursor/mcp.json"),
      r#"{"mcpServers":{"a":{"command":"b"}}}"#,
    )
    .unwrap();

    let report = run(&opts(home.clone(), false, false));
    assert_eq!(report.configured, 1, "{:?}", report.lines);
    let written: Value =
      serde_json::from_str(&fs::read_to_string(home.join(".cursor/mcp.json")).unwrap()).unwrap();
    assert_eq!(written["mcpServers"]["a"]["command"], "b");
    assert_eq!(
      written["mcpServers"][SERVER_NAME]["command"],
      "/usr/local/bin/firecrawl-local"
    );
    assert!(written["mcpServers"].get("firecrawl").is_none());
    assert!(home.join(".cursor/mcp.json.firecrawl-bak").exists());
    // Tools that are not installed get no config file.
    assert!(!home.join(".codex/config.toml").exists());
    assert!(!home.join(".claude.json").exists());
    let _ = fs::remove_dir_all(&home);
  }

  #[test]
  fn run_does_not_overwrite_hosted_or_differing_local_without_replace() {
    let home = std::env::temp_dir().join(format!("fc-init-replace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(home.join(".cursor")).unwrap();
    let original = r#"{
      "mcpServers": {
        "firecrawl": {"command": "npx", "args": ["-y", "firecrawl-mcp"]},
        "firecrawl-local": {"command": "/old/path", "args": ["mcp"]}
      }
    }"#;
    fs::write(home.join(".cursor/mcp.json"), original).unwrap();

    let skipped = run(&opts(home.clone(), false, false));
    assert_eq!(skipped.configured, 0, "{:?}", skipped.lines);
    assert!(
      skipped.lines.iter().any(
        |l| l.contains("existing \"firecrawl-local\" server differs") && l.contains("--replace")
      ),
      "{:?}",
      skipped.lines
    );
    assert!(
      skipped.lines.iter().any(|l| l.contains("/old/path")),
      "dry-run/skip output should show the existing entry: {:?}",
      skipped.lines
    );
    assert!(
      skipped
        .lines
        .iter()
        .any(|l| l.contains("left existing \"firecrawl\" server unchanged")),
      "{:?}",
      skipped.lines
    );
    let unchanged = fs::read_to_string(home.join(".cursor/mcp.json")).unwrap();
    let unchanged_v: Value = serde_json::from_str(&unchanged).unwrap();
    assert_eq!(
      unchanged_v["mcpServers"]["firecrawl-local"]["command"],
      "/old/path"
    );
    assert!(!home.join(".cursor/mcp.json.firecrawl-bak").exists());

    let dry = run(&opts(home.clone(), true, true));
    assert_eq!(dry.configured, 0, "{:?}", dry.lines);
    assert!(
      dry.lines.iter().any(|l| l.contains("would be updated")),
      "{:?}",
      dry.lines
    );
    assert!(
      dry
        .lines
        .iter()
        .any(|l| l.contains("existing \"firecrawl-local\" entry that would be replaced")),
      "{:?}",
      dry.lines
    );
    assert!(
      dry.lines.iter().any(|l| l.contains("/old/path")),
      "{:?}",
      dry.lines
    );
    let still = fs::read_to_string(home.join(".cursor/mcp.json")).unwrap();
    assert_eq!(still, unchanged, "dry-run must not write");

    let written = run(&opts(home.clone(), false, true));
    assert_eq!(written.configured, 1, "{:?}", written.lines);
    let after: Value =
      serde_json::from_str(&fs::read_to_string(home.join(".cursor/mcp.json")).unwrap()).unwrap();
    assert_eq!(
      after["mcpServers"][SERVER_NAME]["command"],
      "/usr/local/bin/firecrawl-local"
    );
    assert_eq!(after["mcpServers"]["firecrawl"]["command"], "npx");
    assert!(home.join(".cursor/mcp.json.firecrawl-bak").exists());
    let _ = fs::remove_dir_all(&home);
  }
}
