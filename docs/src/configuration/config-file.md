# Config File (TOML)

`github-backup` supports a TOML configuration file, making it easy to manage complex backup configurations without long command lines.

## Loading a Config File

```bash
github-backup --config /etc/github-backup/config.toml
```

Or with the short form:

```bash
github-backup -c /etc/github-backup/config.toml
```

Without `--config`, `$XDG_CONFIG_HOME/github-backup/config.toml` is loaded when
it exists: `~/.config/github-backup/config.toml` on Linux and macOS (when
`XDG_CONFIG_HOME` is unset), `%APPDATA%\github-backup\config.toml` on Windows.
The log names the file it loaded.  To ignore it for one run, pass
`--config /dev/null` (an empty file is a valid configuration).

## Precedence

The file supplies defaults; the command line and the environment are applied
on top.  The exact rules, because "the command line always wins" is not true
for every kind of setting:

| Kind of setting | Rule |
|-----------------|------|
| Single values (`owner`, `token`, `app_id`, `app_key_path`, `app_installation_id`, `output`, `concurrency`, `api_url`, `clone_host`, `report`, `mirror_*` values including `mirror_type`, `s3_*` values, `since`) | A value given on the command line (or in its environment variable) wins; the file is used only when the command line gave none. |
| `clone_type` | A `--clone-type` given on the command line wins, including `--clone-type mirror`.  The file applies only when the flag was not given. |
| Switches (`org`, `all`, `repositories`, `issues`, ..., `lfs`, `prune`, `prefer_ssh`, `mirror_private`, `mirror_public`, `s3_include_assets`) | **Either one turns it on.**  A category that is `true` in the file is turned off for one run with `--skip <name>`; the other switches only by editing the file. |
| Lists (`include_repos`, `exclude_repos`, `skip`) | The entries of the file and of the command line are **combined**. |

Categories have one more rule: when neither the command line nor the file
selects any category, everything is backed up, as with `all = true`.

Settings that belong to a mirror or S3 destination (`mirror_type`,
`mirror_owner`, `mirror_public`, `s3_region`, `s3_prefix`, ...) may come from
either place, but need the destination (`mirror_to`, `s3_bucket`) from one of
them; without it they are a usage error.

```bash
# Config: owner = "octocat", concurrency = 4
# Override concurrency for this run only:
github-backup --config config.toml --concurrency 16
```

A config file that cannot be read or contains an unknown key is an error
(exit status `1`): every key is checked, so a typo such as `issuez = true` is
reported instead of silently ignored.

## Full Config File Example

```toml
# /etc/github-backup/config.toml

# ── Identity ───────────────────────────────────────────────────────────────
owner = "octocat"

# Authentication (prefer GITHUB_TOKEN environment variable instead)
# token = "ghp_xxx"
# ... or a GitHub App instead of a token:
# app_id       = "Iv23li0123456789abcd"
# app_key_path = "/etc/github-backup/app.pem"

# Output directory
output = "/var/backup/github"

# Parallelism
concurrency = 8

# Target type (default: user)
# org = true

# ── Clone behaviour ────────────────────────────────────────────────────────
# clone_type = "mirror"  # "mirror", "bare", "full", "shallow:<depth>" or { shallow = <depth> }
# prefer_ssh  = false
# lfs         = false
# prune       = false   # true: delete refs that were deleted on GitHub

# ── Backup categories ──────────────────────────────────────────────────────
# With no category key at all, everything is backed up (as with all = true).

# Enable the categories of `--all` (clone_starred and action_runs stay opt-in)
# all = true
# skip = ["hooks"]   # leave categories out of the default / all

# Or enable individually:
repositories     = true
forks            = false
private          = true

issues           = true
issue_comments   = true
issue_events     = false
issue_relations  = false

pulls            = true
pull_comments    = true
pull_commits     = false
pull_reviews     = true

labels           = true
milestones       = true
releases         = true
release_assets   = false

hooks            = false
security_advisories = true
wikis            = true

starred          = true
watched          = false
followers        = false
following        = false
gists            = true
starred_gists    = false

# ── GitHub Actions ─────────────────────────────────────────────────────────
actions          = true
# action_runs   = false  # opt-in; can be large for active repos

# ── Deployment environments ─────────────────────────────────────────────────
environments     = true

# ── Discussions, packages and projects ─────────────────────────────────────
discussions      = true   # comments, replies and categories (GraphQL)
packages         = false  # requires the read:packages OAuth scope
projects         = false  # Projects (v2); requires the read:project scope

# ── Organisation-specific ───────────────────────────────────────────────────
org_members      = false
org_teams        = false

# ── Reporting ─────────────────────────────────────────────────────────────
# report = "/var/log/github-backup/report.json"

# ── Mirror to Gitea/Codeberg ───────────────────────────────────────────────
# mirror_to      = "https://codeberg.org"
# mirror_type    = "gitea"            # or "gitlab"
# mirror_token   = "cb_token"         # or use MIRROR_TOKEN env var
# mirror_owner   = "alice"
# mirror_public  = false   # true: mirrors of public repositories are public
# mirror_private = false   # explicit form of the default

# ── S3-compatible storage ──────────────────────────────────────────────────
# s3_bucket       = "my-github-backup"
# s3_region       = "us-east-1"
# s3_prefix       = "github/"
# s3_endpoint     = ""  # Leave blank for AWS; set for B2/MinIO/R2/etc.
# s3_access_key   = ""  # or use AWS_ACCESS_KEY_ID env var
# s3_secret_key   = ""  # or use AWS_SECRET_ACCESS_KEY env var
# s3_include_assets = false
```

## Minimal Config File

```toml
owner = "octocat"
output = "/var/backup/github"
```

This backs up everything (no category is selected).  To back up only some
categories, name them:

```toml
owner = "octocat"
output = "/var/backup/github"
repositories = true
issues = true
```

Then run:

```bash
GITHUB_TOKEN=ghp_xxx github-backup --config config.toml
```

## Full Automated Backup

A complete config for a nightly scheduled backup:

```toml
owner       = "my-org"
org         = true
output      = "/var/backup/github"
concurrency = 8
all         = true

# JSON report for monitoring
report = "/var/log/github-backup/report.json"

# Mirror to Codeberg after each run
mirror_to    = "https://codeberg.org"
mirror_owner = "my-org-mirror"

# Sync JSON metadata to S3
s3_bucket = "my-github-backup"
s3_region = "eu-west-1"
s3_prefix = "nightly/"
```

Run with just:

```bash
GITHUB_TOKEN=ghp_xxx MIRROR_TOKEN=cb_xxx \
  AWS_ACCESS_KEY_ID=AKID AWS_SECRET_ACCESS_KEY=SECRET \
  github-backup --config /etc/github-backup/config.toml
```

## Security

- Set file permissions to `0600` to prevent other users reading your token:

  ```bash
  chmod 600 /etc/github-backup/config.toml
  ```

- Prefer environment variables (`GITHUB_TOKEN`, `MIRROR_TOKEN`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`) over storing secrets in the config file, especially in multi-user environments.

## Config File Schema

### Core

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `owner` | string | the token's account | GitHub username or org |
| `token` | string | — | Personal access token (prefer env var) |
| `app_id` | string | — | GitHub App client ID or App ID: authenticate as the App instead of with a token (see [GitHub App](../getting-started/authentication.md#github-app)) |
| `app_key_path` | path | — | Path of the GitHub App's private key (`.pem`); the key itself may instead be in `GITHUB_APP_PRIVATE_KEY`, never in this file |
| `app_installation_id` | integer | the App's installation on `owner` | GitHub App installation to act as |
| `api_url` | string | `https://api.github.com` | GitHub API base URL (for GitHub Enterprise Server) |
| `clone_host` | string | *(from API)* | Override git clone hostname (GHES split-hostname) |
| `output` | path | `.` | Output root directory |
| `concurrency` | integer | `4` | Parallel repository backup count |
| `org` | bool | `false` | Treat owner as an organisation |
| `report` | path | — | Write the JSON summary report to this file |

### Clone Behaviour

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `clone_type` | string or table | `mirror` | `"mirror"`, `"bare"`, `"full"`, `"shallow:<depth>"` (for example `"shallow:3"`) or the table form `{ shallow = 3 }` |
| `prefer_ssh` | bool | `false` | Use SSH clone URLs instead of HTTPS |
| `lfs` | bool | `false` | Also fetch Git LFS objects (needs `git-lfs`) |
| `prune` | bool | `false` | Delete branches and tags from the clone when they were deleted on GitHub |
| `verify_git` | bool | `false` | Check every repository with `git fsck` after each clone and update (`--verify-git`) |
| `git_timeout` | integer | `600` | Seconds a git command may stay silent before it is stopped (`--git-timeout`) |
| `no_prune` | bool | — | Deprecated and ignored (not pruning is the default); still accepted so old files load |

### Backup Categories

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `all` | bool | `false` | Enable the categories of `--all` (not `clone_starred`, `action_runs`).  Also what happens when no category key is set |
| `skip` | string array | `[]` | Categories to leave out, named as for `--skip` (`["hooks", "release-assets"]`) |
| `repositories` | bool | `false` | Clone repositories |
| `forks` | bool | `false` | Include forks |
| `private` | bool | `false` | Include private repos |
| `issues` | bool | `false` | Back up issues |
| `issue_comments` | bool | `false` | Back up issue comments |
| `issue_events` | bool | `false` | Back up issue events |
| `issue_relations` | bool | `false` | Back up sub-issues and blocked-by / blocking dependencies |
| `pulls` | bool | `false` | Back up pull requests |
| `pull_comments` | bool | `false` | Back up PR comments |
| `pull_commits` | bool | `false` | Back up PR commits |
| `pull_reviews` | bool | `false` | Back up PR reviews |
| `labels` | bool | `false` | Back up labels |
| `milestones` | bool | `false` | Back up milestones |
| `releases` | bool | `false` | Back up releases |
| `release_assets` | bool | `false` | Download release assets |
| `hooks` | bool | `false` | Back up webhooks (admin access required) |
| `security_advisories` | bool | `false` | Back up security advisories |
| `wikis` | bool | `false` | Clone wikis |
| `starred` | bool | `false` | Back up starred repos list (JSON) |
| `clone_starred` | bool | `false` | Clone every starred repo (opt-in; can be large) |
| `watched` | bool | `false` | Back up watched repos |
| `followers` | bool | `false` | Back up followers |
| `following` | bool | `false` | Back up following |
| `gists` | bool | `false` | Back up gists |
| `starred_gists` | bool | `false` | Back up starred gists |
| `topics` | bool | `false` | Back up repository topics |
| `branches` | bool | `false` | Back up branch list, branch protection rules (admin access) and rulesets |
| `deploy_keys` | bool | `false` | Back up deploy keys (admin access required) |
| `collaborators` | bool | `false` | Back up collaborator list (write access required) |
| `org_members` | bool | `false` | Back up org member list (organisation targets only) |
| `org_teams` | bool | `false` | Back up org team list (organisation targets only) |
| `actions` | bool | `false` | Back up GitHub Actions workflow metadata |
| `action_runs` | bool | `false` | Back up workflow run history (opt-in; can be large) |
| `environments` | bool | `false` | Back up deployment environment configurations |
| `discussions` | bool | `false` | Back up GitHub Discussions with their comments, replies and categories (GraphQL API) |
| `projects` | bool | `false` | Back up the owner's Projects (v2): projects, fields, items with field values |
| `packages` | bool | `false` | Back up GitHub Packages metadata for the target user or organisation |
| `commit_comments` | bool | `false` | Back up the comments made on commits of each repository |
| `attachments` | bool | `false` | Download the files attached to issues, pull requests, comments and release notes |
| `include_repos` | string array | `[]` | Only back up repos whose **name** (not `owner/name`) matches one of these glob patterns; a TOML array (`["a-*", "b"]`), not a comma-separated string |
| `exclude_repos` | string array | `[]` | Exclude repos whose name matches one of these glob patterns (a TOML array) |
| `since` | string | — | Expert override, same as `--since`: a date (`2026-01-01`) or timestamp.  Applied to every run and never stored; leave it unset and the tool tracks its own per-repository watermarks |

### Mirror Destination

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `mirror_to` | string | — | Push mirrors to this base URL |
| `mirror_type` | string | `gitea` | `"gitea"` (Gitea, Codeberg, Forgejo) or `"gitlab"` |
| `mirror_token` | string | — | API token for the mirror host (prefer `MIRROR_TOKEN` env var) |
| `mirror_owner` | string | — | Owner name at the mirror destination |
| `mirror_private` | bool | `false` | Create every mirror private (the default).  Wins if `mirror_public` is also set |
| `mirror_public` | bool | `false` | Create mirrors of public repositories as public; private ones stay private |

### S3-Compatible Storage

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `s3_bucket` | string | — | S3 bucket name (setting it enables the S3 sync of the JSON metadata) |
| `s3_region` | string | `us-east-1` | AWS region (or equivalent for B2/MinIO/R2) |
| `s3_prefix` | string | `""` | Key prefix for all objects |
| `s3_endpoint` | string | — | Custom endpoint for S3-compatible services |
| `s3_access_key` | string | — | AWS access key ID (prefer `AWS_ACCESS_KEY_ID` env var) |
| `s3_secret_key` | string | — | AWS secret access key (prefer `AWS_SECRET_ACCESS_KEY` env var) |
| `s3_include_assets` | bool | `false` | Also upload release binary assets to S3 |

## GitHub Enterprise Server Config

```toml
owner    = "my-org"
org      = true
output   = "/var/backup/github-enterprise"
api_url  = "https://github.example.com/api/v3"
# Needed only when API host and clone host differ (separate load balancers)
# clone_host = "github-git.example.com"
all      = true
```

## Incremental Backups

Nothing needs to be configured: every run records a watermark per repository
in `<output>/<owner>/json/backup_state.json` and the next run uses it (see
[Incremental runs](../monitoring.md#incremental-runs-and-the-state-file)).  The
`since` key is only an override and should normally stay unset; a fixed
`since` date in a file that is used for every run defeats the watermarks.

## Repository Filter Config

```toml
owner        = "octocat"
output       = "/var/backup/github"
repositories = true

# Only back up repos whose names start with "rust-" or equal "my-tool"
include_repos = ["rust-*", "my-tool"]

# But skip any repo whose name ends in "-archive" (patterns match the repository
# name only; there is no pattern for GitHub's "archived" flag)
exclude_repos = ["*-archive"]
```

## Options That Cannot Be Set in the File

These flags have no config key and must come from the command line (or, where
one exists, the environment): `--config`, `--print-config-template`,
`--doctor`, `--check`, `--list-scopes`, `--device-auth`, `--oauth-client-id`,
`--oauth-scopes`, `--full`, `--s3-session-token`, `--s3-delete-stale`,
`--dry-run`, `--every`, `--manifest`, `--verify`, `--prometheus-metrics`,
`--diff-with`, `--notify-webhook`, `--notify-format`, `--history-size`,
`--restore`, `--restore-target-org`, `--restore-into-source`, `--restore-yes`,
`--encrypt-key`, `--decrypt`, `--decrypt-input`, `--decrypt-output`,
`--completions`, `--quiet`, `--verbose` and `--tui`, and the deprecated
`--keep-last` and `--max-age-days`.  A file that tries to
set one of them is rejected as an unknown key.

## The Template

`github-backup --print-config-template` prints an annotated file with every
key commented out, so the unedited template is a valid, empty configuration.
Every key is optional; the comments give each default.
