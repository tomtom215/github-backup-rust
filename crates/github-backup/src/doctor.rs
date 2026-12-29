// SPDX-License-Identifier: MIT
// Copyright 2026 Tom F

//! Pre-flight diagnostics for the `--doctor` and `--check` flags.
//!
//! Designed for non-technical end users who would otherwise have to
//! decipher a 200-line backtrace to discover that `git` was not on the
//! `PATH`.  Every check produces a single line with one of three status
//! prefixes, optionally followed by a remediation hint:
//!
//! ```text
//! ✓  git binary           (version 2.43.0)
//! ✗  github connectivity  cannot resolve api.github.com
//!    → check your network, firewall, or set HTTPS_PROXY
//! ⚠  token scopes         missing read:org for org member backup
//!    → regenerate the token with the read:org scope added
//! ```
//!
//! The mapping is `Pass = 0`, `Warn = 0`, `Fail = 1` for exit-code
//! purposes — warnings do not block the run.

use std::time::Duration;

use github_backup_client::{ClientError, GitHubClient};
use github_backup_types::config::{AppCredential, Credential};

use crate::account::{AccountKind, Api};
use crate::cli::Args;

/// Outcome of a single check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The check succeeded outright.
    Pass,
    /// The check succeeded but the caller might want to know something.
    Warn,
    /// The check failed and the backup will almost certainly fail too.
    Fail,
}

impl Status {
    fn glyph(self, ansi: bool) -> &'static str {
        if !ansi {
            return match self {
                Status::Pass => "[ ok ]",
                Status::Warn => "[warn]",
                Status::Fail => "[fail]",
            };
        }
        match self {
            // Green check, yellow caution, red cross.
            Status::Pass => "\x1b[32m✓\x1b[0m",
            Status::Warn => "\x1b[33m⚠\x1b[0m",
            Status::Fail => "\x1b[31m✗\x1b[0m",
        }
    }
}

/// A single diagnostic line.
#[derive(Debug, Clone)]
pub struct Check {
    /// Status produced by the check.
    pub status: Status,
    /// Short label identifying the check (left-aligned to a 24-char column).
    pub label: String,
    /// Free-form detail to print after the label.
    pub detail: String,
    /// Optional remediation hint shown indented under the line.
    pub hint: Option<String>,
}

impl Check {
    /// Constructs a passing check.
    pub fn pass(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            status: Status::Pass,
            label: label.into(),
            detail: detail.into(),
            hint: None,
        }
    }

    /// Constructs a warning check (non-blocking).
    pub fn warn(
        label: impl Into<String>,
        detail: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            status: Status::Warn,
            label: label.into(),
            detail: detail.into(),
            hint: Some(hint.into()),
        }
    }

    /// Constructs a failing check (blocking — backup will not start).
    pub fn fail(
        label: impl Into<String>,
        detail: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            status: Status::Fail,
            label: label.into(),
            detail: detail.into(),
            hint: Some(hint.into()),
        }
    }

    /// Renders this check as a single (or multi-line, with hint) string.
    #[must_use]
    pub fn render(&self, ansi: bool) -> String {
        let mut out = format!(
            "{}  {:<24}  {}",
            self.status.glyph(ansi),
            self.label,
            self.detail
        );
        if let Some(ref hint) = self.hint {
            out.push('\n');
            out.push_str("     → ");
            out.push_str(hint);
        }
        out
    }
}

/// Aggregate result of a diagnostic run.
#[derive(Debug, Default)]
pub struct Report {
    /// Ordered list of checks performed.
    pub checks: Vec<Check>,
}

impl Report {
    /// Adds a check to the report.
    pub fn push(&mut self, check: Check) {
        self.checks.push(check);
    }

    /// Returns the number of failing (blocking) checks.
    #[must_use]
    pub fn failures(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == Status::Fail)
            .count()
    }

    /// Returns the number of warning checks.
    #[must_use]
    pub fn warnings(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == Status::Warn)
            .count()
    }

    /// Renders the full report (one line per check, hints inline).
    #[must_use]
    pub fn render(&self, ansi: bool) -> String {
        self.checks
            .iter()
            .map(|c| c.render(ansi))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ── Individual checks ────────────────────────────────────────────────────

/// Checks that `git` is installed and at least `MIN_GIT_VERSION`.
///
/// Non-technical users frequently install `github-backup` and discover
/// only at the first clone that `git` was never on their `PATH`.
/// Catching this up-front saves a confusing error several minutes in.
pub fn check_git_binary() -> Check {
    const MIN_MAJOR: u32 = 2;
    const MIN_MINOR: u32 = 20;
    use std::process::Command;
    match Command::new("git").arg("--version").output() {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if let Some((maj, min)) = parse_git_version(&stdout)
                && (maj, min) < (MIN_MAJOR, MIN_MINOR)
            {
                return Check::warn(
                    "git binary",
                    format!("found {stdout}"),
                    format!("recommend git ≥ {MIN_MAJOR}.{MIN_MINOR}"),
                );
            }
            Check::pass("git binary", stdout)
        }
        Ok(o) => Check::fail(
            "git binary",
            format!("`git --version` exited {}", o.status.code().unwrap_or(-1)),
            "install git from https://git-scm.com/downloads",
        ),
        Err(_) => Check::fail("git binary", "`git` is not on the PATH", git_install_hint()),
    }
}

/// Returns a platform-appropriate hint for installing git.
fn git_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "install with `brew install git` or from https://git-scm.com/downloads"
    } else if cfg!(target_os = "linux") {
        "install with your package manager: `apt install git` / `dnf install git` / `pacman -S git`"
    } else if cfg!(target_os = "windows") {
        "install from https://git-scm.com/download/win or `winget install Git.Git`"
    } else {
        "install git from https://git-scm.com/downloads"
    }
}

/// Parses `git version 2.43.0` (with optional trailing build info) into
/// `(major, minor)`.  Returns `None` if the output is in an unexpected
/// format.
pub(crate) fn parse_git_version(s: &str) -> Option<(u32, u32)> {
    let rest = s.strip_prefix("git version ")?;
    let mut parts = rest.split(['.', '-']);
    let maj = parts.next()?.parse().ok()?;
    let min = parts.next()?.parse().ok()?;
    Some((maj, min))
}

/// Checks that the output directory exists (or can be created) and is
/// writable by the current user.
pub fn check_output_dir(path: Option<&std::path::Path>) -> Check {
    let Some(dir) = path else {
        return Check::warn(
            "output directory",
            "no --output set; will default to current directory",
            "pass --output <dir> for a stable location",
        );
    };

    if let Err(e) = std::fs::create_dir_all(dir) {
        return Check::fail(
            "output directory",
            format!("cannot create {}: {e}", dir.display()),
            "check permissions on the parent directory",
        );
    }

    let probe = dir.join(".github-backup-doctor-probe");
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Check::pass("output directory", dir.display().to_string())
        }
        Err(e) => Check::fail(
            "output directory",
            format!("not writable: {e}"),
            "fix ownership / mount options, or choose a different --output",
        ),
    }
}

/// Inspects the configured credential and classifies it.
pub fn check_credential(args: &Args) -> Check {
    if let Some(ref tok) = args.token {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            return Check::fail(
                "credential",
                "--token / GITHUB_TOKEN is set but empty",
                "remove the empty value or supply a real token",
            );
        }
        let len = trimmed.len();
        return match token_kind(trimmed) {
            TokenKind::ClassicPat => {
                Check::pass("credential", format!("classic PAT ({len} chars)"))
            }
            TokenKind::FineGrainedPat => {
                Check::pass("credential", format!("fine-grained PAT ({len} chars)"))
            }
            TokenKind::OAuth => Check::pass("credential", format!("OAuth token ({len} chars)")),
            TokenKind::ServerToServer => {
                Check::pass("credential", format!("GitHub App token ({len} chars)"))
            }
            TokenKind::Unknown => Check::warn(
                "credential",
                format!("token does not match a known GitHub prefix ({len} chars)"),
                "expected one of: ghp_, gho_, ghu_, ghs_, ghr_, github_pat_",
            ),
        };
    }
    if args.device_auth {
        return Check::pass("credential", "OAuth device flow");
    }
    Check::warn(
        "credential",
        "no token configured",
        "set GITHUB_TOKEN or pass --token / --device-auth",
    )
}

/// Distinguishes between the recognised GitHub token formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    ClassicPat,
    FineGrainedPat,
    OAuth,
    ServerToServer,
    Unknown,
}

fn token_kind(token: &str) -> TokenKind {
    if token.starts_with("github_pat_") {
        TokenKind::FineGrainedPat
    } else if token.starts_with("ghp_") {
        TokenKind::ClassicPat
    } else if token.starts_with("gho_") {
        TokenKind::OAuth
    } else if token.starts_with("ghu_") || token.starts_with("ghs_") || token.starts_with("ghr_") {
        TokenKind::ServerToServer
    } else {
        TokenKind::Unknown
    }
}

/// Checks the mirror and S3 settings (see `setup::check_destinations`).
pub fn check_destinations(args: &Args) -> Option<Check> {
    if args.mirror_to.is_none() && args.s3_bucket.is_none() {
        return None;
    }
    Some(match crate::setup::check_destinations(args) {
        Ok(()) => Check::pass(
            "mirror / S3 settings",
            [
                args.mirror_to.as_deref().map(|u| format!("mirror to {u}")),
                args.s3_bucket.as_deref().map(|b| format!("S3 bucket {b}")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", "),
        ),
        Err(why) => Check::fail(
            "mirror / S3 settings",
            why,
            "the backup would run and then fail at this step",
        ),
    })
}

/// Checks which categories a run would back up.
pub fn check_categories(args: &Args) -> Check {
    let mut resolved = args.clone();
    resolved.owner.get_or_insert_with(String::new);
    let defaulted = resolved.uses_default_categories();
    let (_, _, opts) = resolved.into_backup_options();
    let list = crate::ui::enabled_category_list(&opts);
    if !crate::cli::categories::any_selected(&opts) {
        return Check::fail(
            "categories",
            "nothing would be backed up",
            "remove some names from --skip / skip",
        );
    }
    if defaulted {
        Check::pass("categories", format!("everything (default): {list}"))
    } else {
        Check::pass("categories", list)
    }
}

/// Checks OWNER: that it exists and whether it is an organisation, or,
/// without OWNER, which account the token belongs to.
pub async fn check_owner(args: &Args, api: &Api) -> Check {
    match args.owner.as_deref() {
        None if args.token.is_none() => Check::fail(
            "owner",
            "no OWNER given and no token to find the account by",
            "pass OWNER, or log in (`gh auth login`) / set GITHUB_TOKEN",
        ),
        None => match api.authenticated_login().await {
            Ok(login) => Check::pass(
                "owner",
                format!("not given: the token's account, {login}, will be backed up"),
            ),
            Err(e) => Check::fail(
                "owner",
                format!("not given, and the token's account is unknown ({e})"),
                "pass OWNER explicitly",
            ),
        },
        Some(owner) => match api.account_kind(owner).await {
            Ok(Some(AccountKind::Organization)) => Check::pass(
                "owner",
                format!(
                    "{owner} is an organisation{}",
                    if args.org {
                        ""
                    } else {
                        " (backed up as one even without --org)"
                    }
                ),
            ),
            Ok(Some(AccountKind::User)) if args.org => Check::warn(
                "owner",
                format!("{owner} is a user, not an organisation"),
                "drop --org / `org = true` (the run treats it as a user)",
            ),
            Ok(Some(AccountKind::User)) => Check::pass("owner", format!("{owner} is a user")),
            Ok(None) => Check::fail(
                "owner",
                format!("no GitHub account named {owner}"),
                "check the spelling of OWNER",
            ),
            Err(e) => Check::warn(
                "owner",
                format!("could not be checked: {e}"),
                "see the API check above",
            ),
        },
    }
}

/// How long `--doctor` waits for the API before calling it unreachable.
const API_CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// Checks the API URL, that the API is reachable (through the proxy
/// environment, exactly as the backup would reach it) and that the credential
/// is accepted.
///
/// This builds the very client the backup uses, so an invalid `--api-url`, a
/// missing CA bundle or a bad proxy shows up here and not minutes into a run.
/// The token is verified with `GET /rate_limit`, which does not consume rate
/// limit: a revoked, expired or mistyped token is a failure, not a pass.
pub async fn check_api(args: &Args) -> Vec<Check> {
    let url = args.api_url.as_deref().unwrap_or("https://api.github.com");
    let token = args
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let credential = match token {
        Some(t) => Credential::Token(t.to_string()),
        None => Credential::Anonymous,
    };
    let client = match GitHubClient::with_api_url(credential, url) {
        Ok(c) => c,
        Err(e) => return vec![client_setup_failure(url, &e)],
    };
    check_api_with(&client, url, token.is_some()).await
}

fn client_setup_failure(url: &str, e: &ClientError) -> Check {
    match e {
        ClientError::App(why) => Check::fail(
            "GitHub App",
            why.clone(),
            "use the unencrypted .pem private key GitHub generated for the App",
        ),
        ClientError::InvalidApiUrl(why) => Check::fail(
            "API url",
            format!("{url}: {why}"),
            "use the https:// base URL of the API, e.g. https://ghe.example.com/api/v3",
        ),
        e => Check::fail(
            "system TLS roots",
            e.to_string(),
            "install your distribution's `ca-certificates` package",
        ),
    }
}

/// Checks the GitHub App settings: an App ID, exactly one private key that can
/// be read, and no token or device flow beside them.  Returns the credential
/// for [`check_app_api`] when they are complete.
pub fn check_app_credential(args: &Args) -> (Check, Option<AppCredential>) {
    let key_env = std::env::var(crate::setup::APP_KEY_ENV).ok();
    match crate::setup::app_credential(args, key_env) {
        Ok(Some(app)) => {
            let source = args.app_key.as_ref().map_or_else(
                || crate::setup::APP_KEY_ENV.to_string(),
                |path| path.display().to_string(),
            );
            (
                Check::pass(
                    "credential",
                    format!("GitHub App {} (key from {source})", app.app_id),
                ),
                Some(app),
            )
        }
        Ok(None) => (check_credential(args), None),
        Err(why) => (
            Check::fail(
                "credential",
                why,
                "see the GitHub App section of the authentication guide",
            ),
            None,
        ),
    }
}

/// Checks a GitHub App against the API, in the order a run depends on them:
/// the App's JWT is accepted (`GET /app`), its installation is found (the
/// configured one, or the one on OWNER), and an installation token is minted
/// and accepted.  The installation's permissions are listed.
pub async fn check_app_api(args: &Args, app: AppCredential) -> Vec<Check> {
    let url = args.api_url.as_deref().unwrap_or("https://api.github.com");
    check_app_api_with(args, app, url, |credential| {
        GitHubClient::with_api_url(credential, url)
    })
    .await
}

/// The checks behind [`check_app_api`]; `new_client` builds the API client for a
/// credential (tests use a plain-HTTP one).
pub(crate) async fn check_app_api_with(
    args: &Args,
    app: AppCredential,
    url: &str,
    new_client: impl Fn(Credential) -> Result<GitHubClient, ClientError>,
) -> Vec<Check> {
    let timed = |what: &'static str| ClientError::Timeout {
        url: format!("{url} ({what})"),
    };
    let client = match new_client(Credential::App(app.clone())) {
        Ok(c) => c,
        Err(e) => return vec![client_setup_failure(url, &e)],
    };
    let mut checks = Vec::new();
    match tokio::time::timeout(API_CHECK_TIMEOUT, client.app_name()).await {
        Ok(Ok(name)) => {
            checks.push(Check::pass("API connectivity", format!("{url} reachable")));
            checks.push(Check::pass("GitHub App", format!("JWT accepted: {name}")));
        }
        Ok(Err(ClientError::ApiError { status, body })) if status == 401 || status == 403 => {
            checks.push(Check::pass("API connectivity", format!("{url} reachable")));
            checks.push(Check::fail(
                "GitHub App",
                format!("JWT refused (HTTP {status}{})", message_suffix(&body)),
                "check --app-id (the App's client ID or App ID), that the key is one of the \
                 App's current private keys, and that the system clock is correct",
            ));
            return checks;
        }
        Ok(Err(e)) => return interpret_api_result(url, false, Err(e)),
        Err(_) => return interpret_api_result(url, false, Err(timed("GET /app"))),
    }
    let found = tokio::time::timeout(
        API_CHECK_TIMEOUT,
        client.app_installation(args.owner.as_deref()),
    )
    .await
    .unwrap_or_else(|_| Err(timed("installation lookup")));
    let installation = match found {
        Ok(i) => i,
        Err(e) => {
            checks.push(Check::fail(
                "installation",
                e.to_string(),
                "install the App on OWNER (the App's settings page, Install App), or pass \
                 --app-installation-id",
            ));
            return checks;
        }
    };
    let kind = if installation.organization {
        "organisation"
    } else {
        "user"
    };
    let detail = format!(
        "{} on {} ({kind}), {} repositories",
        installation.id, installation.account, installation.repository_selection
    );
    match args.owner.as_deref() {
        Some(owner) if !owner.eq_ignore_ascii_case(&installation.account) => {
            checks.push(Check::fail(
                "installation",
                format!("{detail}, but OWNER is {owner}"),
                "drop --app-installation-id, or set OWNER to the installation's account",
            ));
            return checks;
        }
        _ => checks.push(Check::pass("installation", detail)),
    }
    let permissions = installation
        .permissions
        .iter()
        .map(|(name, level)| format!("{name}: {level}"))
        .collect::<Vec<_>>()
        .join(", ");
    checks.push(if installation.permissions.contains_key("contents") {
        Check::pass("permissions", permissions)
    } else {
        Check::warn(
            "permissions",
            permissions,
            "grant the Contents (read) repository permission, or repositories cannot be cloned",
        )
    });

    let app = AppCredential {
        installation_id: Some(installation.id),
        ..app
    };
    let client = match new_client(Credential::App(app)) {
        Ok(c) => c,
        Err(e) => {
            checks.push(client_setup_failure(url, &e));
            return checks;
        }
    };
    let minted = tokio::time::timeout(API_CHECK_TIMEOUT, client.verify_token())
        .await
        .unwrap_or_else(|_| Err(timed("installation token")));
    checks.push(match minted {
        Ok(remaining) => Check::pass(
            "installation token",
            match remaining {
                Some(n) => format!("minted and accepted ({n} API requests left this hour)"),
                None => "minted and accepted".to_string(),
            },
        ),
        Err(e) => Check::fail(
            "installation token",
            e.to_string(),
            "check that the installation is not suspended and the App still has access",
        ),
    });
    checks
}

/// The checks behind [`check_api`], for an already-built client.
pub(crate) async fn check_api_with(
    client: &GitHubClient,
    url: &str,
    has_token: bool,
) -> Vec<Check> {
    let outcome = match tokio::time::timeout(API_CHECK_TIMEOUT, client.verify_token()).await {
        Ok(r) => r,
        Err(_) => Err(ClientError::Timeout {
            url: url.to_string(),
        }),
    };
    interpret_api_result(url, has_token, outcome)
}

fn interpret_api_result(
    url: &str,
    has_token: bool,
    outcome: Result<Option<u64>, ClientError>,
) -> Vec<Check> {
    let reachable = |detail: String| Check::pass("API connectivity", detail);
    let token_failure = |detail: String, hint: &str| Check::fail("token", detail, hint);
    match outcome {
        Ok(remaining) => {
            let mut checks = vec![reachable(format!("{url} reachable"))];
            if has_token {
                checks.push(Check::pass(
                    "token",
                    match remaining {
                        Some(n) => format!("accepted by GitHub ({n} API requests left)"),
                        None => "accepted by GitHub".to_string(),
                    },
                ));
            }
            checks
        }
        // The server answered, so the network is fine.
        Err(ClientError::ApiError { status: 401, body }) => vec![
            reachable(format!("{url} reachable")),
            token_failure(
                format!("rejected by GitHub (HTTP 401{})", message_suffix(&body)),
                "the token is revoked, expired or mistyped; create a new one at \
                 https://github.com/settings/tokens",
            ),
        ],
        Err(ClientError::ApiError { status: 403, body }) => vec![
            reachable(format!("{url} reachable")),
            token_failure(
                format!("refused by GitHub (HTTP 403{})", message_suffix(&body)),
                "check that the token is allowed to use this API (SSO authorisation, \
                 organisation token policy, IP allow list)",
            ),
        ],
        Err(ClientError::ApiError { status: 404, .. }) => vec![
            reachable(format!("{url} reachable")),
            Check::warn(
                "token",
                "could not be verified: the server has no /rate_limit endpoint",
                "check that --api-url is the API base (…/api/v3 for GitHub Enterprise Server)",
            ),
        ],
        Err(ClientError::RateLimitExceeded { .. }) => vec![
            reachable(format!("{url} reachable")),
            Check::warn(
                "token",
                "GitHub is rate limiting this client",
                "wait a while, then run --doctor again",
            ),
        ],
        // Something answered, but not the GitHub API: an HTML page from a
        // captive portal or proxy, or a wrong --api-url.
        Err(e @ (ClientError::Json(_) | ClientError::BodyTooLarge { .. })) => vec![Check::fail(
            "API connectivity",
            format!("{url} answered, but not as the GitHub API does ({e})"),
            "check --api-url (https://HOST/api/v3 for GitHub Enterprise Server) and that no \
             proxy or captive portal answers in its place",
        )],
        Err(e) => {
            let hint = crate::errors::explain_error(&e.to_string()).unwrap_or(
                "check your network, firewall, or set HTTPS_PROXY (and NO_PROXY) for proxied \
                 environments",
            );
            vec![Check::fail("API connectivity", format!("{url}: {e}"), hint)]
        }
    }
}

/// `: <message>` from a GitHub error body, or nothing.
fn message_suffix(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v["message"]
                .as_str()
                .map(|m| m.chars().take(80).collect::<String>())
        })
        .map(|m| format!(": {m}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_git_version_extracts_major_minor() {
        assert_eq!(parse_git_version("git version 2.43.0"), Some((2, 43)));
        assert_eq!(
            parse_git_version("git version 2.39.5 (Apple Git-154)"),
            Some((2, 39))
        );
        assert_eq!(parse_git_version("git version 1.8.3-rc1"), Some((1, 8)));
    }

    #[test]
    fn parse_git_version_rejects_unexpected_output() {
        assert!(parse_git_version("Git for Windows 2.43.0").is_none());
        assert!(parse_git_version("").is_none());
        assert!(parse_git_version("git version foo").is_none());
    }

    #[test]
    fn token_kind_recognises_all_official_prefixes() {
        assert_eq!(token_kind("ghp_abc"), TokenKind::ClassicPat);
        assert_eq!(token_kind("github_pat_abc"), TokenKind::FineGrainedPat);
        assert_eq!(token_kind("gho_abc"), TokenKind::OAuth);
        assert_eq!(token_kind("ghu_abc"), TokenKind::ServerToServer);
        assert_eq!(token_kind("ghs_abc"), TokenKind::ServerToServer);
        assert_eq!(token_kind("ghr_abc"), TokenKind::ServerToServer);
        assert_eq!(token_kind("plain-text"), TokenKind::Unknown);
    }

    #[test]
    fn check_render_includes_hint_when_present() {
        let c = Check::fail("git binary", "missing", "install git");
        let rendered = c.render(false);
        assert!(rendered.contains("git binary"));
        assert!(rendered.contains("missing"));
        assert!(rendered.contains("install git"));
    }

    #[test]
    fn check_render_omits_hint_when_passing() {
        let c = Check::pass("output directory", "/tmp/x");
        let rendered = c.render(false);
        assert!(
            !rendered.contains("→"),
            "passing checks must not show a hint arrow"
        );
    }

    #[test]
    fn report_failures_warnings_counts() {
        let mut r = Report::default();
        r.push(Check::pass("a", "ok"));
        r.push(Check::warn("b", "soft", "hint"));
        r.push(Check::fail("c", "bad", "fix"));
        r.push(Check::fail("d", "bad", "fix"));
        assert_eq!(r.failures(), 2);
        assert_eq!(r.warnings(), 1);
    }

    /// An HTML page or an oversized answer means something other than the
    /// API answered: the hint is about --api-url and proxies, not the network.
    #[test]
    fn an_answer_that_is_not_the_api_points_at_the_api_url() {
        let not_json = serde_json::from_str::<serde_json::Value>("<html>").unwrap_err();
        for e in [
            ClientError::Json(not_json),
            ClientError::BodyTooLarge {
                limit_bytes: 16 << 20,
            },
        ] {
            let checks = interpret_api_result("https://api.github.com", true, Err(e));
            assert_eq!(checks.len(), 1);
            assert_eq!(checks[0].status, Status::Fail);
            assert!(checks[0].detail.contains("not as the GitHub API does"));
            assert!(checks[0].hint.as_deref().unwrap().contains("--api-url"));
        }
    }

    /// Anything else is a connectivity failure, with the shared hint when
    /// there is one and the network hint otherwise.
    #[test]
    fn the_catch_all_uses_the_shared_hints() {
        let checks = interpret_api_result(
            "https://ghe.example/api/v3",
            true,
            Err(ClientError::Pagination("a loop".into())),
        );
        assert_eq!(checks[0].label, "API connectivity");
        assert!(
            checks[0]
                .hint
                .as_deref()
                .unwrap()
                .contains("next-page link")
        );
        let checks = interpret_api_result(
            "https://api.github.com",
            true,
            Err(ClientError::Timeout { url: "x".into() }),
        );
        assert!(checks[0].hint.as_deref().unwrap().contains("HTTPS_PROXY"));
    }

    #[test]
    fn check_output_dir_returns_warn_when_no_path() {
        let c = check_output_dir(None);
        assert_eq!(c.status, Status::Warn);
    }

    #[test]
    fn check_output_dir_passes_for_writable_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let c = check_output_dir(Some(dir.path()));
        assert_eq!(c.status, Status::Pass, "{}", c.render(false));
        // Ensure probe file was cleaned up.
        assert!(!dir.path().join(".github-backup-doctor-probe").exists());
    }
}

#[cfg(test)]
#[path = "doctor_api_tests.rs"]
mod api_tests;
