//! `qv-probe`: tries Bitwarden logins against a real server and reports only what worked.
//!
//! Output rules: never print secrets, tokens, codes, item names or the email. Stdout carries
//! the result lines (or `error: <Variant>`); prompts and warnings go to stderr.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use base64::Engine;
use clap::{Parser, Subcommand, ValueEnum};
use quickvault_core::account::{Account, AccountManager, SystemClock};
use quickvault_core::api::identity::{
    SecondFactor, TokenResponse, TwoFactorChallenge, TwoFactorProvider,
};
use quickvault_core::api::sso::{new_state, sso_url, Pkce, SsoListener, SSO_PORTS};
use quickvault_core::api::sync::CipherRaw;
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key_async, Kdf, MasterKey};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::session::KeyChain;
use quickvault_core::store::AccountStore;
use quickvault_core::vault::Context;
use quickvault_core::Error;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

/// How long `login-sso` waits for the browser to come back.
const SSO_TIMEOUT: Duration = Duration::from_secs(300);
/// Login requests per login, counting the first one.
const MAX_SECOND_FACTOR_ROUNDS: usize = 4;

#[derive(Parser)]
#[command(name = "qv-probe", about = "Try Bitwarden logins; prints no secrets")]
struct Cli {
    /// `us`, `eu`, or the URL of a self-hosted server
    /// (not needed for `search`)
    #[arg(long, value_parser = parse_server)]
    server: Option<Region>,
    /// Folder of the saved accounts (default: Application Support/QuickVault/probe-store)
    #[arg(long)]
    store: Option<PathBuf>,
    /// Official client id to present to the server
    #[arg(long, value_enum, default_value = "cli")]
    client: ClientArg,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum ClientArg {
    Cli,
    Desktop,
}

// The subcommand names (`login-password`, `login-sso`, ...) come from the plan.
#[allow(clippy::enum_variant_names)]
#[derive(Subcommand)]
enum Command {
    /// Email and master password (read from the terminal, not echoed)
    LoginPassword {
        #[arg(long)]
        email: String,
        /// Save the account (encrypted) into the store after a successful login
        #[arg(long)]
        save: bool,
    },
    /// Personal API key (client id and secret read from the terminal)
    LoginApikey {
        /// Save the account (encrypted) into the store after a successful login
        #[arg(long)]
        save: bool,
    },
    /// SSO through the web vault; the browser returns to http://localhost:8065-8070
    LoginSso {
        /// Organization SSO identifier
        #[arg(long)]
        org: String,
        /// Email to fill in on the web vault page (optional, never printed)
        #[arg(long)]
        email: Option<String>,
        /// Save the account (encrypted) into the store after a successful login
        #[arg(long)]
        save: bool,
    },
    /// Unlock the saved accounts offline (master password asked per account) and search them
    Search {
        query: String,
        /// Page URL to rank matching items first
        #[arg(long)]
        url: Option<Url>,
    },
}

fn parse_server(s: &str) -> Result<Region, String> {
    match s {
        "us" => Ok(Region::Us),
        "eu" => Ok(Region::Eu),
        other => {
            let url: Url = other
                .parse()
                .map_err(|_| "expected `us`, `eu` or a URL".to_string())?;
            if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
                return Err("expected `us`, `eu` or an http(s) URL".to_string());
            }
            Ok(Region::SelfHosted(url))
        }
    }
}

/// The stdout error line. Details are shown only where they are compile-time strings of the
/// core crate (`Crypto`, `InvalidEncString`, `Sso`, `Protocol`, `Storage`) or numbers. The server message is
/// untrusted text: it goes to stderr through [`server_message_line`], never to stdout.
fn error_line(e: &Error) -> String {
    match e {
        Error::Server { status, .. } => format!("error: Server({status})"),
        Error::Crypto(m) => format!("error: Crypto({m})"),
        Error::InvalidEncString(m) => format!("error: InvalidEncString({m})"),
        Error::MacMismatch => "error: MacMismatch".into(),
        Error::UnsupportedEncType(7) => {
            "error: UnsupportedEncType(7: COSE / v2 account encryption is not supported)".into()
        }
        Error::UnsupportedEncType(n) => format!("error: UnsupportedEncType({n})"),
        Error::NoMasterPasswordKey => format!("error: NoMasterPasswordKey({e})"),
        Error::InvalidCredentials => "error: InvalidCredentials".into(),
        Error::NewDeviceVerificationRequired => "error: NewDeviceVerificationRequired".into(),
        Error::TwoFactorRequired(_) => "error: TwoFactorRequired".into(),
        Error::RateLimited => "error: RateLimited".into(),
        Error::Network(_) => "error: Network".into(),
        Error::Sso(m) => format!("error: Sso({m})"),
        Error::Protocol(m) => format!("error: Protocol({m})"),
        Error::Storage(m) => format!("error: Storage({m})"),
        Error::Locked => "error: Locked".into(),
        Error::SessionExpired => "error: SessionExpired".into(),
        Error::KeyRotated => "error: KeyRotated (remove the account and add it again)".into(),
        Error::UnknownAccount => "error: UnknownAccount".into(),
        Error::UnknownItem => "error: UnknownItem".into(),
        Error::AccountExists => "error: AccountExists".into(),
        Error::RepromptRequired => "error: RepromptRequired".into(),
        Error::PasswordHidden => "error: PasswordHidden".into(),
        Error::InsecureServerUrl => "error: InsecureServerUrl".into(),
    }
}

/// Longest server message the probe shows, in characters.
const SERVER_MESSAGE_MAX: usize = 200;

/// For `Error::Server`: `server message: <text>` for stderr. A self-hosted server is not
/// trusted, so control characters (terminal escapes, C0 and C1) are removed and the text
/// is cut to 200 characters. `None` for other errors or an empty message.
fn server_message_line(e: &Error) -> Option<String> {
    let Error::Server { message, .. } = e else {
        return None;
    };
    let clean: String = message
        .chars()
        .filter(|c| !c.is_control())
        .take(SERVER_MESSAGE_MAX)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| format!("server message: {clean}"))
}

#[derive(Debug)]
enum Fail {
    Core(Error),
    Message(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Core(e)
    }
}

fn fail(m: &str) -> Fail {
    Fail::Message(m.to_string())
}

// ---- input ----

/// Reads secrets and answers. `QV_PROBE_STDIN=1` reads line by line from stdin (tests);
/// otherwise secrets come from the terminal without echo. Unit tests use a script.
struct Input {
    source: Source,
}

enum Source {
    Terminal,
    Stdin,
    /// Unit tests only.
    #[cfg_attr(not(test), allow(dead_code))]
    Script(RefCell<VecDeque<String>>),
}

impl Input {
    fn new() -> Input {
        let source = if std::env::var("QV_PROBE_STDIN").as_deref() == Ok("1") {
            Source::Stdin
        } else {
            Source::Terminal
        };
        Input { source }
    }

    #[cfg(test)]
    fn scripted(lines: &[&str]) -> Input {
        Input {
            source: Source::Script(RefCell::new(lines.iter().map(|s| s.to_string()).collect())),
        }
    }

    fn prompt(text: &str) {
        eprint!("{text}");
        let _ = std::io::stderr().flush();
    }

    fn scripted_line(&self) -> Option<String> {
        match &self.source {
            Source::Script(lines) => lines.borrow_mut().pop_front(),
            _ => None,
        }
    }

    /// Empty input or end of input fails with `error: no input`.
    fn secret(&self, text: &str) -> Result<Zeroizing<String>, Fail> {
        Self::prompt(text);
        let read = match &self.source {
            // The replacement takes an owned reader and could swallow later lines;
            // this one borrows the shared stdin buffer, which test mode needs.
            #[allow(deprecated)]
            Source::Stdin => rpassword::read_password_from_bufread(&mut std::io::stdin().lock()),
            Source::Terminal => rpassword::read_password(),
            Source::Script(_) => self
                .scripted_line()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
        };
        match read {
            // Not trimmed: a master password may start or end with spaces.
            Ok(s) if !s.is_empty() => Ok(Zeroizing::new(s)),
            _ => Err(fail("error: no input")),
        }
    }

    /// A non-secret answer (menu choice, client id), echoed normally.
    fn line(&self, text: &str) -> Result<String, Fail> {
        Self::prompt(text);
        let read = match &self.source {
            Source::Script(_) => self.scripted_line(),
            _ => {
                let mut s = String::new();
                match std::io::stdin().lock().read_line(&mut s) {
                    Ok(n) if n > 0 => Some(s),
                    _ => None,
                }
            }
        };
        match read {
            Some(s) if !s.trim().is_empty() => Ok(s.trim().to_string()),
            _ => Err(fail("error: no input")),
        }
    }
}

// ---- device identity file ----

fn device_file_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("QV_PROBE_DEVICE_FILE") {
        return Some(PathBuf::from(p));
    }
    Some(
        dirs::home_dir()?
            .join("Library/Application Support/QuickVault")
            .join("probe-device.json"),
    )
}

fn client_id_of(c: ClientArg) -> ClientId {
    match c {
        ClientArg::Cli => ClientId::Cli,
        ClientArg::Desktop => ClientId::Desktop,
    }
}

/// Loads the stored device id (keeping it when `--client` changes) or creates one.
/// The file holds only `id` and `client_id`. It is written with mode 0600.
fn load_device_at(path: Option<&Path>, client: ClientId) -> DeviceIdentity {
    let mut device = DeviceIdentity::new_random(client);
    let Some(path) = path else {
        return device;
    };
    let stored = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let stored_id = stored
        .as_ref()
        .and_then(|v| v["id"].as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let stored_client = stored
        .as_ref()
        .and_then(|v| v["client_id"].as_str().map(str::to_owned));
    if let Some(id) = stored_id {
        device.id = id;
    }
    if let Err(e) = save_device(path, &device) {
        eprintln!("warning: could not save device file: {e}");
    }
    if stored_id.is_some() && stored_client.as_deref() != Some(client.as_str()) {
        eprintln!("device: same device id, client id now {}", client.as_str());
    }
    device
}

fn save_device(path: &Path, device: &DeviceIdentity) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body = serde_json::json!({
        "id": device.id.to_string(),
        "client_id": device.client_id.as_str(),
    });
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // `mode` applies only to new files.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    f.write_all(body.to_string().as_bytes())
}

// ---- browser ----

/// Opens `url` with macOS `open` (or the program in `QV_PROBE_BROWSER`). The URL is not
/// printed: Duo and SSO URLs carry state values and the Duo request names the user.
fn open_in_browser(url: &Url) -> Result<(), Fail> {
    let program = std::env::var("QV_PROBE_BROWSER").unwrap_or_else(|_| "open".into());
    match std::process::Command::new(program)
        .arg(url.as_str())
        .status()
    {
        Ok(s) if s.success() => Ok(()),
        _ => Err(fail("error: could not open the browser")),
    }
}

// ---- two-factor providers ----

fn provider_name(p: &TwoFactorProvider) -> String {
    match p {
        TwoFactorProvider::Authenticator => "Authenticator".into(),
        TwoFactorProvider::Email => "Email".into(),
        TwoFactorProvider::Duo => "Duo".into(),
        TwoFactorProvider::YubiKey => "YubiKey".into(),
        TwoFactorProvider::OrganizationDuo => "OrganizationDuo".into(),
        TwoFactorProvider::WebAuthn => "WebAuthn".into(),
        TwoFactorProvider::Other(n) => format!("Other({n})"),
    }
}

/// The offered providers the probe can handle, in server order.
fn supported_providers(providers: &[TwoFactorProvider]) -> Result<Vec<TwoFactorProvider>, Fail> {
    let supported: Vec<TwoFactorProvider> = providers
        .iter()
        .copied()
        .filter(|p| {
            matches!(
                p,
                TwoFactorProvider::Authenticator
                    | TwoFactorProvider::Email
                    | TwoFactorProvider::Duo
                    | TwoFactorProvider::OrganizationDuo
                    | TwoFactorProvider::WebAuthn
            )
        })
        .collect();
    if supported.is_empty() {
        let names: Vec<String> = providers.iter().map(provider_name).collect();
        return Err(Fail::Message(format!(
            "error: unsupported two-factor provider(s): {}",
            names.join(", ")
        )));
    }
    Ok(supported)
}

/// Fails with a printable message when the probe cannot handle any offered provider.
fn pick_provider(
    input: &Input,
    providers: &[TwoFactorProvider],
) -> Result<TwoFactorProvider, Fail> {
    let supported = supported_providers(providers)?;
    if supported.len() == 1 {
        eprintln!("two-factor: using {}", provider_name(&supported[0]));
        return Ok(supported[0]);
    }
    for (i, p) in supported.iter().enumerate() {
        eprintln!("  {}) {}", i + 1, provider_name(p));
    }
    let choice = input.line("Two-factor provider number: ")?;
    choice
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| supported.get(i).copied())
        .ok_or_else(|| fail("error: invalid choice"))
}

/// The Duo `AuthUrl` of the challenge, checked like the web vault's
/// `duo-redirect.ts` (`redirectToDuoFrameless`): https, no credentials, no port,
/// host `api-<x>.duosecurity.com` or `api-<x>.duofederal.com`, path `/oauth/v1/authorize`.
fn duo_auth_url(raw: &serde_json::Value, provider: TwoFactorProvider) -> Result<Url, Fail> {
    let bad = || fail("error: invalid Duo data");
    let text = raw
        .get(provider.id().to_string())
        .and_then(|v| v.get("AuthUrl"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(bad)?;
    let url: Url = text.parse().map_err(|_| bad())?;
    let host = url.host_str().unwrap_or("");
    let label_ok = |rest: &str| {
        rest.strip_prefix("api-")
            .is_some_and(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    let host_ok = [".duosecurity.com", ".duofederal.com"]
        .iter()
        .any(|suffix| host.strip_suffix(suffix).is_some_and(label_ok));
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.path() != "/oauth/v1/authorize"
        || !host_ok
    {
        return Err(bad());
    }
    Ok(url)
}

/// Duo returns the browser to `{vault}/duo-redirect-connector.html?client=..&code=..&state=..`.
/// The server expects the token `code|state` (bitwarden/server
/// DuoUniversalTokenService.cs, `ValidateDuoUniversalTokenAsync` splits on `|`).
fn parse_duo_result(pasted: &str) -> Result<Zeroizing<String>, Fail> {
    let bad = || fail("error: invalid Duo result");
    let url: Url = pasted.trim().parse().map_err(|_| bad())?;
    let mut code = None;
    let mut state = None;
    for (k, v) in url.query_pairs() {
        match &*k {
            "code" => code = Some(Zeroizing::new(v.into_owned())),
            "state" => state = Some(Zeroizing::new(v.into_owned())),
            _ => {}
        }
    }
    match (code, state) {
        (Some(c), Some(s)) if !c.is_empty() && !s.is_empty() && !c.contains('|') => {
            Ok(Zeroizing::new(format!("{}|{}", *c, *s)))
        }
        _ => Err(bad()),
    }
}

/// The web vault WebAuthn connector in its v2 form with `deeplinkScheme=https`: after the
/// key is read it navigates to `https://<appLinkHost>/webauthn-callback?data=<assertion>`
/// (bitwarden/clients apps/web/src/connectors/webauthn.ts and common.ts,
/// `buildMobileDeeplinkUriFromParam`). `appLinkHost` follows the vault host
/// (bitwarden.com, bitwarden.eu, ...), with bitwarden.com as the fallback for any other
/// host. No `bitwarden://` link is involved.
fn webauthn_connector_url(env: &Environment, raw: &serde_json::Value) -> Result<Url, Fail> {
    let provider = raw
        .get(TwoFactorProvider::WebAuthn.id().to_string())
        .filter(|v| v.is_object())
        .ok_or_else(|| fail("error: invalid WebAuthn data"))?;
    let payload = serde_json::json!({
        "data": provider.to_string(),
        "headerText": "QuickVault",
        "btnText": "Read security key",
        "btnReturnText": "Continue",
    });
    let encoded = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
    let mut url = env
        .web_vault
        .join("webauthn-connector.html")
        .map_err(|_| fail("error: invalid server URL"))?;
    url.query_pairs_mut()
        .append_pair("data", &encoded)
        .append_pair("deeplinkScheme", "https");
    Ok(url)
}

/// True unless `env` is the US or EU cloud (`--server us|eu`).
fn is_self_hosted(env: &Environment) -> bool {
    *env != Environment::from_region(&Region::Us).unwrap()
        && *env != Environment::from_region(&Region::Eu).unwrap()
}

/// On a self-hosted server the WebAuthn result passes through bitwarden.com: the
/// connector's `https` callback host (`appLinkHost`) follows the vault host, and a host
/// that is not a Bitwarden cloud host falls back to bitwarden.com. Ask before that; only
/// a typed `yes` goes on.
fn webauthn_consent(input: &Input, env: &Environment) -> Result<(), Fail> {
    if !is_self_hosted(env) {
        return Ok(());
    }
    eprintln!("warning: on a self-hosted server, the security-key result passes through");
    eprintln!("warning: bitwarden.com in your browser (in the page address).");
    match input.line("Type yes to go on: ") {
        Ok(answer) if answer == "yes" => Ok(()),
        _ => Err(fail("error: webauthn declined")),
    }
}

/// Reads the assertion JSON from the pasted callback address.
fn parse_webauthn_result(pasted: &str) -> Result<Zeroizing<String>, Fail> {
    let bad = || fail("error: invalid WebAuthn result");
    let url: Url = pasted.trim().parse().map_err(|_| bad())?;
    let mut data = None;
    for (k, v) in url.query_pairs() {
        match &*k {
            "error" => return Err(fail("error: WebAuthn connector reported an error")),
            "data" => data = Some(Zeroizing::new(v.into_owned())),
            _ => {}
        }
    }
    let data = data.ok_or_else(bad)?;
    let v: serde_json::Value = serde_json::from_str(&data).map_err(|_| bad())?;
    if v.get("id").and_then(serde_json::Value::as_str).is_none()
        || !v.get("response").is_some_and(serde_json::Value::is_object)
    {
        return Err(bad());
    }
    Ok(data)
}

// ---- login flow ----

/// The first login request; the second-factor rounds repeat it.
enum Grant<'a> {
    Password {
        email: &'a str,
        hash: &'a str,
    },
    Sso {
        code: &'a str,
        verifier: &'a str,
        port: u16,
    },
}

async fn attempt(
    api: &ApiClient,
    grant: &Grant<'_>,
    device: &DeviceIdentity,
    second: Option<&SecondFactor>,
) -> Result<TokenResponse, Error> {
    match grant {
        Grant::Password { email, hash } => api.login_password(email, hash, device, second).await,
        Grant::Sso {
            code,
            verifier,
            port,
        } => {
            api.login_sso_code_with(code, verifier, *port, device, second)
                .await
        }
    }
}

/// Combines what the user gave so far: a repeat request keeps the two-factor token when a
/// new-device code is asked for next, and the other way round.
fn build_second(
    two_factor: &Option<(TwoFactorProvider, Zeroizing<String>)>,
    otp: &Option<Zeroizing<String>>,
) -> Option<SecondFactor> {
    match (two_factor, otp) {
        (Some((provider, token)), Some(otp)) => Some(SecondFactor::Combined {
            provider: *provider,
            token: token.clone(),
            remember: false,
            new_device_otp: otp.clone(),
        }),
        (Some((provider, token)), None) => Some(SecondFactor::TwoFactor {
            provider: *provider,
            token: token.clone(),
            remember: false,
        }),
        (None, Some(otp)) => Some(SecondFactor::NewDeviceOtp(otp.clone())),
        (None, None) => None,
    }
}

/// Asks the server to mail an email two-factor code.
async fn request_email_code(
    api: &ApiClient,
    grant: &Grant<'_>,
    device: &DeviceIdentity,
    challenge: &TwoFactorChallenge,
) -> Result<(), Fail> {
    match grant {
        Grant::Password { email, hash } => api.send_email_login_code(email, hash, device).await?,
        Grant::Sso { .. } => match (&challenge.email, &challenge.sso_email_session_token) {
            (Some(email), Some(token)) => {
                api.send_email_login_code_sso(email, token, device).await?
            }
            _ => return Err(fail("error: no SSO email session token")),
        },
    }
    Ok(())
}

/// Gets the token for the chosen provider: a typed code, or for Duo and WebAuthn the
/// address the browser ends on, pasted back (read without echo: it holds the code).
/// `email_prompts` counts earlier email-code prompts of this login.
#[allow(clippy::too_many_arguments)]
async fn second_factor_token(
    api: &ApiClient,
    env: &Environment,
    input: &Input,
    grant: &Grant<'_>,
    device: &DeviceIdentity,
    provider: TwoFactorProvider,
    challenge: &TwoFactorChallenge,
    email_prompts: usize,
) -> Result<Zeroizing<String>, Fail> {
    match provider {
        TwoFactorProvider::Email => {
            // When Email is the only provider, the server mails a code together with the
            // challenge (Bitwarden and Vaultwarden). Asking again would send a second
            // code, so the first prompt only waits for it. Later rounds offer a resend.
            let server_sent = challenge.providers == [TwoFactorProvider::Email];
            if email_prompts == 0 && server_sent {
                eprintln!("two-factor: the server sent a code to your email.");
            } else if email_prompts == 0 {
                request_email_code(api, grant, device, challenge).await?;
                eprintln!("two-factor: a code was sent to your email.");
            } else if input.line("Send a new email code? (yes/no): ")? == "yes" {
                request_email_code(api, grant, device, challenge).await?;
                eprintln!("two-factor: a new code was sent to your email.");
            }
            input.secret("Two-factor code: ")
        }
        TwoFactorProvider::Duo | TwoFactorProvider::OrganizationDuo => {
            let url = duo_auth_url(&challenge.raw, provider)?;
            open_in_browser(&url)?;
            eprintln!("duo: finish the Duo prompt in the browser.");
            eprintln!("duo: then copy the full address of the page it lands on.");
            let pasted = input.secret("Paste the address (not echoed): ")?;
            parse_duo_result(&pasted)
        }
        TwoFactorProvider::WebAuthn => {
            let url = webauthn_connector_url(env, &challenge.raw)?;
            webauthn_consent(input, env)?;
            open_in_browser(&url)?;
            eprintln!("webauthn: click the button and use the security key in the browser.");
            eprintln!("webauthn: then copy the full address of the page it lands on.");
            let pasted = input.secret("Paste the address (not echoed): ")?;
            parse_webauthn_result(&pasted)
        }
        _ => input.secret("Two-factor code: "),
    }
}

/// Runs the grant with the 2FA and new-device retries.
async fn login_with_second_factor(
    api: &ApiClient,
    env: &Environment,
    input: &Input,
    grant: &Grant<'_>,
    device: &DeviceIdentity,
) -> Result<TokenResponse, Fail> {
    let mut two_factor: Option<(TwoFactorProvider, Zeroizing<String>)> = None;
    let mut otp: Option<Zeroizing<String>> = None;
    let mut email_prompts = 0;
    for _ in 0..MAX_SECOND_FACTOR_ROUNDS {
        let second = build_second(&two_factor, &otp);
        match attempt(api, grant, device, second.as_ref()).await {
            Ok(t) => return Ok(t),
            Err(Error::TwoFactorRequired(challenge)) => {
                let provider = pick_provider(input, &challenge.providers)?;
                let token = second_factor_token(
                    api,
                    env,
                    input,
                    grant,
                    device,
                    provider,
                    &challenge,
                    email_prompts,
                )
                .await?;
                if provider == TwoFactorProvider::Email {
                    email_prompts += 1;
                }
                two_factor = Some((provider, token));
            }
            Err(Error::NewDeviceVerificationRequired) => {
                otp = Some(input.secret("New device verification code (from email): ")?);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(fail("error: too many second-factor rounds"))
}

fn describe_kdf(kdf: &Kdf) -> String {
    match kdf {
        Kdf::Pbkdf2 { iterations } => format!("pbkdf2 iterations={iterations}"),
        Kdf::Argon2id {
            iterations,
            memory_mib,
            parallelism,
        } => format!(
            "argon2id iterations={iterations} memory_mib={memory_mib} parallelism={parallelism}"
        ),
    }
}

/// How many cipher names decrypt, in total and split into personal and org ciphers.
/// Counts only: no name is kept or printed.
#[derive(Debug, Default, PartialEq)]
struct CipherCounts {
    ok: usize,
    total: usize,
    personal_ok: usize,
    personal_total: usize,
    org_ok: usize,
    org_total: usize,
    with_item_key: usize,
}

impl CipherCounts {
    fn lines(&self) -> Vec<String> {
        vec![
            format!("cipher names decrypted: {}/{}", self.ok, self.total),
            format!("personal: {}/{}", self.personal_ok, self.personal_total),
            format!("org: {}/{}", self.org_ok, self.org_total),
            format!("ciphers with item key: {}", self.with_item_key),
        ]
    }
}

fn count_ciphers(chain: &KeyChain, ciphers: &[CipherRaw]) -> CipherCounts {
    let mut c = CipherCounts::default();
    for cipher in ciphers {
        // The decrypted name is dropped (and zeroed) at once.
        let ok = chain
            .key_for(cipher)
            .and_then(|k| cipher.name.decrypt_to_string(&k))
            .is_ok();
        c.total += 1;
        c.ok += usize::from(ok);
        if cipher.organization_id.is_some() {
            c.org_total += 1;
            c.org_ok += usize::from(ok);
        } else {
            c.personal_total += 1;
            c.personal_ok += usize::from(ok);
        }
        c.with_item_key += usize::from(cipher.key.is_some());
    }
    c
}

/// Syncs, decrypts the user key and prints the success lines.
async fn finish(
    api: &ApiClient,
    token: &TokenResponse,
    master_key: &MasterKey,
    kdf: &Kdf,
) -> Result<(), Fail> {
    let sync = api.sync(&token.access_token).await?;
    let protected = match token.key.as_ref() {
        Some(k) => k,
        None => sync.profile.protected_user_key()?,
    };
    let user_key = master_key.decrypt_user_key(protected)?;
    let chain = KeyChain::build(user_key, &sync.profile)?;
    println!("login: ok");
    println!("kdf: {}", describe_kdf(kdf));
    println!("user key: decrypted");
    println!("orgs: {}", sync.profile.organizations.len());
    println!("ciphers: {}", sync.ciphers.len());
    for line in count_ciphers(&chain, &sync.ciphers).lines() {
        println!("{line}");
    }
    println!("skipped ciphers: {}", sync.skipped_ciphers);
    println!(
        "failed orgs: {}",
        chain.failed_orgs().len() + sync.profile.skipped_orgs
    );
    Ok(())
}

// ---- saved accounts and search ----

fn store_root(arg: Option<&Path>) -> Result<PathBuf, Fail> {
    if let Some(p) = arg {
        return Ok(p.to_path_buf());
    }
    dirs::home_dir()
        .map(|h| h.join("Library/Application Support/QuickVault/probe-store"))
        .ok_or_else(|| fail("error: no home directory for the store"))
}

/// Writes the account into the store after a successful login.
#[allow(clippy::too_many_arguments)]
async fn save_account(
    root: PathBuf,
    api: &ApiClient,
    region: &Region,
    device: &DeviceIdentity,
    email: &str,
    kdf: Kdf,
    mk: &MasterKey,
    token: TokenResponse,
) -> Result<(), Fail> {
    // The manager is loaded first: `add` rejects a duplicate of a listed account and
    // cleans up the files of the rejected one.
    let store = AccountStore::open(root.clone())?;
    let mut manager = AccountManager::load(AccountStore::open(root)?, Box::new(SystemClock))?;
    let account =
        Account::create_from_login(&store, api, region.clone(), device, email, kdf, mk, token)
            .await?;
    manager.add(account).await?;
    println!("saved: ok");
    Ok(())
}

/// Never the email: only the position and the region.
fn region_label(r: &Region) -> &'static str {
    match r {
        Region::Us => "us",
        Region::Eu => "eu",
        Region::SelfHosted(_) => "self-hosted",
    }
}

const SEARCH_LIMIT: usize = 10;
const SEARCH_RUNS: u32 = 100;

async fn search_saved(
    root: PathBuf,
    input: &Input,
    query: &str,
    url: Option<Url>,
) -> Result<(), Fail> {
    let store = AccountStore::open(root.clone())?;
    let mut manager = AccountManager::load(AccountStore::open(root)?, Box::new(SystemClock))?;
    let infos = manager.accounts();
    if infos.is_empty() {
        return Err(fail("error: no saved accounts"));
    }
    // Passwords first, so the unlock timing does not include typing.
    let mut passwords = Vec::new();
    for (i, info) in infos.iter().enumerate() {
        passwords.push(input.secret(&format!(
            "Master password for account {} ({}): ",
            i + 1,
            region_label(&info.region)
        ))?);
    }
    let started = Instant::now();
    let mut items = 0;
    let mut counts = Vec::new();
    for (info, password) in infos.iter().zip(passwords) {
        manager
            .account_mut(info.id)?
            .unlock_with_password(&store, password)
            .await?;
        manager.refresh_index(info.id)?;
        items += manager.account_mut(info.id)?.summaries()?.len();
        counts.push(manager.account_mut(info.id)?.item_counts()?);
    }
    let unlock_ms = started.elapsed().as_millis();

    let ctx = url.map(|u| Context {
        url: Some(u),
        ..Context::default()
    });
    let hits = manager.search(query, ctx.as_ref(), SEARCH_LIMIT);
    let started = Instant::now();
    for _ in 0..SEARCH_RUNS {
        std::hint::black_box(manager.search(
            std::hint::black_box(query),
            ctx.as_ref(),
            SEARCH_LIMIT,
        ));
    }
    let search_us = started.elapsed().as_micros() / u128::from(SEARCH_RUNS);

    // Names, subtitles and the first URI host are printed on purpose: seeing the hits is
    // the point of this command. Nothing secret is ever part of a summary.
    for hit in &hits {
        let account = manager.account_mut(hit.id.account)?;
        if let Some(item) = account.summaries()?.iter().find(|s| s.id == hit.id) {
            let host = item
                .uris
                .first()
                .and_then(|u| Url::parse(&u.uri).ok())
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_default();
            println!(
                "{}  |  {}  |  {}",
                item.name,
                item.subtitle.as_deref().unwrap_or(""),
                host
            );
        }
    }
    println!("unlock ms: {unlock_ms}");
    println!("index items: {items}");
    for (i, c) in counts.iter().enumerate() {
        println!(
            "account {}: stored {}, trashed {}, usable {}, skipped {}, failed orgs {}",
            i + 1,
            c.stored,
            c.trashed,
            c.usable,
            c.skipped,
            c.failed_orgs
        );
    }
    println!("search us: {search_us}");
    Ok(())
}

async fn run(cli: Cli) -> Result<(), Fail> {
    let input = Input::new();
    if let Command::Search { query, url } = cli.command {
        return search_saved(store_root(cli.store.as_deref())?, &input, &query, url).await;
    }
    let region = cli
        .server
        .clone()
        .ok_or_else(|| fail("error: --server is required for login commands"))?;
    let env = Environment::from_region(&region)?;
    let api = ApiClient::new(env.clone());
    let device = load_device_at(device_file_path().as_deref(), client_id_of(cli.client));
    let save_root = |save: bool| -> Result<Option<PathBuf>, Fail> {
        save.then(|| store_root(cli.store.as_deref())).transpose()
    };

    match cli.command {
        Command::Search { .. } => unreachable!("handled above"),
        Command::LoginPassword { email, save } => {
            let root = save_root(save)?;
            let password = input.secret("Master password: ")?;
            let kdf = api.prelogin(&email).await?;
            let mk = derive_master_key_async(password.clone(), email.clone(), kdf.clone()).await?;
            let hash = mk.password_hash(&password);
            let grant = Grant::Password {
                email: &email,
                hash: &hash,
            };
            let token = login_with_second_factor(&api, &env, &input, &grant, &device).await?;
            let kdf = token.kdf.clone().unwrap_or(kdf);
            finish(&api, &token, &mk, &kdf).await?;
            match root {
                Some(root) => {
                    save_account(root, &api, &region, &device, &email, kdf, &mk, token).await
                }
                None => Ok(()),
            }
        }
        Command::LoginApikey { save } => {
            let root = save_root(save)?;
            let client_id = input.line("API key client_id (user.<uuid>): ")?;
            let secret = input.secret("API key client_secret: ")?;
            let password = input.secret("Master password (to decrypt): ")?;
            let token = api.login_api_key(&client_id, &secret, &device).await?;
            let sync = api.sync(&token.access_token).await?;
            let email = sync.profile.email.clone();
            let kdf = api.prelogin(&email).await?;
            let mk = derive_master_key_async(password, email.clone(), kdf.clone()).await?;
            finish(&api, &token, &mk, &kdf).await?;
            match root {
                Some(root) => {
                    save_account(root, &api, &region, &device, &email, kdf, &mk, token).await
                }
                None => Ok(()),
            }
        }
        Command::LoginSso { org, email, save } => {
            let root = save_root(save)?;
            let pkce = Pkce::new();
            let state = new_state();
            let listener = SsoListener::bind(SSO_PORTS).await?;
            let url = sso_url(
                &env,
                device.client_id,
                listener.port(),
                &state,
                &pkce.challenge,
                email.as_deref().unwrap_or(""),
                &org,
            );
            eprintln!(
                "sso: opening the web vault; waiting on http://localhost:{}",
                listener.port()
            );
            open_in_browser(&url)?;
            let (port, code) = listener.wait(state, SSO_TIMEOUT).await?;
            let code = Zeroizing::new(code);
            eprintln!("sso: callback received");
            let grant = Grant::Sso {
                code: &code,
                verifier: &pkce.verifier,
                port,
            };
            let token = login_with_second_factor(&api, &env, &input, &grant, &device).await?;
            let sync = api.sync(&token.access_token).await?;
            // TDE / Key Connector accounts have no master-password key: say so before
            // asking for a password that does not exist.
            if token.key.is_none() {
                sync.profile.protected_user_key()?;
            }
            let email = sync.profile.email.clone();
            let kdf = match token.kdf.clone() {
                Some(kdf) => kdf,
                None => api.prelogin(&email).await?,
            };
            let password = input.secret("Master password (to decrypt): ")?;
            let mk = derive_master_key_async(password, email.clone(), kdf.clone()).await?;
            finish(&api, &token, &mk, &kdf).await?;
            match root {
                Some(root) => {
                    save_account(root, &api, &region, &device, &email, kdf, &mk, token).await
                }
                None => Ok(()),
            }
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(fail) => {
            match fail {
                Fail::Core(e) => {
                    println!("{}", error_line(&e));
                    if let Some(line) = server_message_line(&e) {
                        eprintln!("{line}");
                    }
                }
                Fail::Message(m) => println!("{m}"),
            }
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_values() {
        assert!(matches!(parse_server("us"), Ok(Region::Us)));
        assert!(matches!(parse_server("eu"), Ok(Region::Eu)));
        assert!(matches!(
            parse_server("https://vault.example.org"),
            Ok(Region::SelfHosted(_))
        ));
        assert!(parse_server("nonsense").is_err());
        assert!(parse_server("ftp://x.y").is_err());
    }

    #[test]
    fn error_lines() {
        assert_eq!(error_line(&Error::RateLimited), "error: RateLimited");
        assert_eq!(
            error_line(&Error::KeyRotated),
            "error: KeyRotated (remove the account and add it again)"
        );
        assert_eq!(
            error_line(&Error::Server {
                status: 502,
                message: "secret-ish".into()
            }),
            "error: Server(502)"
        );
        // Fixed core strings are safe to show.
        assert_eq!(
            error_line(&Error::Crypto("unknown KDF type")),
            "error: Crypto(unknown KDF type)"
        );
        assert_eq!(
            error_line(&Error::InvalidEncString("missing type prefix")),
            "error: InvalidEncString(missing type prefix)"
        );
        assert_eq!(
            error_line(&Error::UnsupportedEncType(7)),
            "error: UnsupportedEncType(7: COSE / v2 account encryption is not supported)"
        );
        assert_eq!(
            error_line(&Error::UnsupportedEncType(0)),
            "error: UnsupportedEncType(0)"
        );
        assert_eq!(
            error_line(&Error::NoMasterPasswordKey),
            "error: NoMasterPasswordKey(account has no master-password key (TDE / Key Connector not supported))"
        );
    }

    #[test]
    fn server_message_goes_to_stderr_cleaned_and_cut() {
        let e = Error::Server {
            status: 400,
            message: "bad\u{1b}[31m red\u{7}\r\nline".into(),
        };
        assert_eq!(
            server_message_line(&e).as_deref(),
            Some("server message: bad[31m redline")
        );
        let long = Error::Server {
            status: 500,
            message: "x".repeat(500),
        };
        let line = server_message_line(&long).unwrap();
        assert_eq!(line.len(), "server message: ".len() + 200);
        let empty = Error::Server {
            status: 500,
            message: "\u{1b}\u{1b}".into(),
        };
        assert!(server_message_line(&empty).is_none());
        assert!(server_message_line(&Error::RateLimited).is_none());
        // C1 controls (for example CSI, U+009B) are stripped too.
        let c1 = Error::Server {
            status: 500,
            message: "a\u{9b}31mb".into(),
        };
        assert_eq!(
            server_message_line(&c1).as_deref(),
            Some("server message: a31mb")
        );
    }

    #[test]
    fn cipher_counts_cover_every_cipher() {
        use quickvault_core::api::sync::{CipherRaw, Profile};
        use quickvault_core::crypto::{EncString, SymmetricKey};
        let user = SymmetricKey::generate();
        let other = SymmetricKey::generate();
        let profile: Profile = serde_json::from_value(serde_json::json!({
            "id": "11111111-2222-3333-4444-555555555555",
            "email": "a@b.c",
            "key": EncString::encrypt(b"x", &user).to_string(),
        }))
        .unwrap();
        let chain = KeyChain::build(user.clone(), &profile).unwrap();
        let cipher = |name_key: &SymmetricKey, org: Option<&str>, item_key: Option<String>| {
            serde_json::from_value::<CipherRaw>(serde_json::json!({
                "id": "11111111-2222-3333-4444-555555555555",
                "organizationId": org,
                "type": 1,
                "name": EncString::encrypt(b"n", name_key).to_string(),
                "key": item_key,
            }))
            .unwrap()
        };
        let item = SymmetricKey::generate();
        let wrapped = EncString::encrypt(&item.to_bytes(), &user).to_string();
        let ciphers = vec![
            cipher(&user, None, None),
            cipher(&other, None, None),
            cipher(&item, None, Some(wrapped)),
            // The org is not in the key chain: counted as an org cipher that fails.
            cipher(&other, Some("aaaaaaaa-0000-0000-0000-000000000001"), None),
        ];
        let c = count_ciphers(&chain, &ciphers);
        assert_eq!(
            c.lines(),
            vec![
                "cipher names decrypted: 2/4".to_string(),
                "personal: 2/3".to_string(),
                "org: 0/1".to_string(),
                "ciphers with item key: 1".to_string(),
            ]
        );
    }

    fn msg(r: Result<impl std::fmt::Debug, Fail>) -> String {
        match r {
            Err(Fail::Message(m)) => m,
            Err(Fail::Core(e)) => error_line(&e),
            Ok(v) => panic!("expected failure, got {v:?}"),
        }
    }

    #[test]
    fn supported_providers_filters_and_orders() {
        use TwoFactorProvider::*;
        assert_eq!(
            supported_providers(&[Authenticator, Email]).unwrap(),
            vec![Authenticator, Email]
        );
        assert_eq!(
            supported_providers(&[YubiKey, Duo, WebAuthn, OrganizationDuo]).unwrap(),
            vec![Duo, WebAuthn, OrganizationDuo]
        );
        assert_eq!(
            msg(supported_providers(&[YubiKey, Other(5)])),
            "error: unsupported two-factor provider(s): YubiKey, Other(5)"
        );
    }

    #[test]
    fn pick_provider_cases() {
        use TwoFactorProvider::*;
        // One supported provider: no question asked.
        let input = Input::scripted(&[]);
        assert_eq!(
            pick_provider(&input, &[YubiKey, Authenticator]).unwrap(),
            Authenticator
        );
        // Unsupported only.
        assert!(msg(pick_provider(&input, &[YubiKey])).starts_with("error: unsupported"));
        // Mixed: the menu lists only the supported ones.
        let input = Input::scripted(&["2"]);
        assert_eq!(
            pick_provider(&input, &[Authenticator, YubiKey, Email]).unwrap(),
            Email
        );
        let input = Input::scripted(&["3"]);
        assert_eq!(
            msg(pick_provider(&input, &[Authenticator, YubiKey, Email])),
            "error: invalid choice"
        );
        let input = Input::scripted(&[]);
        assert_eq!(
            msg(pick_provider(&input, &[Authenticator, Email])),
            "error: no input"
        );
    }

    #[test]
    fn empty_input_is_no_input() {
        let input = Input::scripted(&[""]);
        assert_eq!(msg(input.secret("x: ")), "error: no input");
        let input = Input::scripted(&[]);
        assert_eq!(msg(input.line("x: ")), "error: no input");
    }

    fn temp_file() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("probe-device.json");
        (d, p)
    }

    #[test]
    fn device_file_keeps_id_and_updates_client() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, path) = temp_file();
        let a = load_device_at(Some(&path), ClientId::Cli);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["client_id"], "cli");
        assert_eq!(stored["id"], a.id.to_string());

        let b = load_device_at(Some(&path), ClientId::Desktop);
        assert_eq!(b.id, a.id);
        assert_eq!(b.client_id, ClientId::Desktop);
        assert_eq!(b.device_type, 7);
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["client_id"], "desktop");
        assert_eq!(stored["id"], a.id.to_string());

        // A loose mode is tightened on the next write.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let c = load_device_at(Some(&path), ClientId::Cli);
        assert_eq!(c.id, a.id);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn second_factor_keeps_both_parts() {
        use TwoFactorProvider::*;
        let tf = Some((Authenticator, Zeroizing::new("111".to_string())));
        let otp = Some(Zeroizing::new("222".to_string()));
        assert!(build_second(&None, &None).is_none());
        assert!(matches!(
            build_second(&tf, &None),
            Some(SecondFactor::TwoFactor { token, .. }) if *token == "111"
        ));
        assert!(matches!(
            build_second(&None, &otp),
            Some(SecondFactor::NewDeviceOtp(o)) if *o == "222"
        ));
        assert!(matches!(
            build_second(&tf, &otp),
            Some(SecondFactor::Combined { token, new_device_otp, provider: Authenticator, .. })
                if *token == "111" && *new_device_otp == "222"
        ));
    }

    #[test]
    fn duo_auth_url_is_validated() {
        let raw =
            |u: &str| serde_json::json!({"2": {"Host": "api-x.duosecurity.com", "AuthUrl": u}});
        let ok = "https://api-1a2b.duosecurity.com/oauth/v1/authorize?response_type=code&request=x";
        assert_eq!(
            duo_auth_url(&raw(ok), TwoFactorProvider::Duo)
                .unwrap()
                .as_str(),
            ok
        );
        for bad in [
            "http://api-1a2b.duosecurity.com/oauth/v1/authorize",
            "https://evil.example/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com.evil.example/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com/other",
            "https://u:p@api-1a2b.duosecurity.com/oauth/v1/authorize",
            "https://api-1a2b.duosecurity.com:8443/oauth/v1/authorize",
        ] {
            assert!(
                duo_auth_url(&raw(bad), TwoFactorProvider::Duo).is_err(),
                "{bad}"
            );
        }
        // OrganizationDuo reads its own entry.
        assert!(duo_auth_url(&raw(ok), TwoFactorProvider::OrganizationDuo).is_err());
        let org = serde_json::json!({"6": {"AuthUrl": ok}});
        assert!(duo_auth_url(&org, TwoFactorProvider::OrganizationDuo).is_ok());
    }

    #[test]
    fn duo_result_from_pasted_address() {
        let t = parse_duo_result(
            "https://vault.bitwarden.com/duo-redirect-connector.html?client=web&code=C0de%2B&state=St.1",
        )
        .unwrap();
        assert_eq!(t.as_str(), "C0de+|St.1");
        assert_eq!(
            parse_duo_result("  https://x/y?state=s&code=c \n")
                .unwrap()
                .as_str(),
            "c|s"
        );
        assert_eq!(
            msg(parse_duo_result("https://x/y?code=c")),
            "error: invalid Duo result"
        );
        assert_eq!(
            msg(parse_duo_result("not a url")),
            "error: invalid Duo result"
        );
    }

    #[test]
    fn webauthn_connector_url_carries_challenge() {
        use base64::Engine;
        let env = Environment::from_region(&Region::Us).unwrap();
        let provider = serde_json::json!({"challenge": "Y2g", "allowCredentials": [], "rpId": "bitwarden.com"});
        let raw = serde_json::json!({"7": provider});
        let url = webauthn_connector_url(&env, &raw).unwrap();
        assert_eq!(
            url.origin().ascii_serialization(),
            "https://vault.bitwarden.com"
        );
        assert_eq!(url.path(), "/webauthn-connector.html");
        let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(q.get("deeplinkScheme").map(String::as_str), Some("https"));
        assert!(!q.contains_key("parent") && !q.contains_key("v"));
        // `+` must be percent-encoded: the connector turns a literal `+` into a space.
        assert!(!url.query().unwrap().contains('+'));
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(q["data"].as_bytes())
            .unwrap();
        let obj: serde_json::Value = serde_json::from_slice(&decoded).unwrap();
        let inner: serde_json::Value = serde_json::from_str(obj["data"].as_str().unwrap()).unwrap();
        assert_eq!(inner, provider);
        for key in ["headerText", "btnText", "btnReturnText"] {
            assert!(obj[key]
                .as_str()
                .is_some_and(|s| !s.is_empty() && !s.contains('%')));
        }
        assert!(obj.get("mobile").is_none() && obj.get("callbackUri").is_none());
        assert!(webauthn_connector_url(&env, &serde_json::json!({"0": null})).is_err());
    }

    #[test]
    fn webauthn_on_self_hosted_needs_typed_yes() {
        let cloud = Environment::from_region(&Region::Us).unwrap();
        let eu = Environment::from_region(&Region::Eu).unwrap();
        let own = Environment::from_region(&Region::SelfHosted(
            "https://vw.example.test".parse().unwrap(),
        ))
        .unwrap();
        assert!(!is_self_hosted(&cloud) && !is_self_hosted(&eu) && is_self_hosted(&own));
        // Cloud: no question.
        assert!(webauthn_consent(&Input::scripted(&[]), &cloud).is_ok());
        // Self-hosted: only an exact `yes` goes on.
        assert!(webauthn_consent(&Input::scripted(&["yes"]), &own).is_ok());
        for answer in [&["no"][..], &["y"], &["YES please"], &[]] {
            assert_eq!(
                msg(webauthn_consent(&Input::scripted(answer), &own)),
                "error: webauthn declined"
            );
        }
    }

    #[test]
    fn webauthn_result_from_pasted_address() {
        let data = r#"{"id":"abc","rawId":"abc","type":"public-key","extensions":{},"response":{"authenticatorData":"a","clientDataJson":"b","signature":"c"}}"#;
        let mut u: Url = "https://bitwarden.com/webauthn-callback".parse().unwrap();
        u.query_pairs_mut().append_pair("data", data);
        assert_eq!(parse_webauthn_result(u.as_str()).unwrap().as_str(), data);
        assert_eq!(
            msg(parse_webauthn_result(
                "https://bitwarden.com/webauthn-callback?error=No%20data."
            )),
            "error: WebAuthn connector reported an error"
        );
        assert_eq!(
            msg(parse_webauthn_result(
                "https://bitwarden.com/webauthn-callback?data=%7B%7D"
            )),
            "error: invalid WebAuthn result"
        );
        assert_eq!(
            msg(parse_webauthn_result("nonsense")),
            "error: invalid WebAuthn result"
        );
    }

    // ---- second-factor loop against a scripted local server ----

    async fn fake_identity(
        responses: Vec<(&'static str, String)>,
    ) -> (Url, tokio::task::JoinHandle<Vec<String>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base: Url = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let handle = tokio::spawn(async move {
            let mut bodies = Vec::new();
            for (status, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(h) = text.find("\r\n\r\n") {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if buf.len() >= h + 4 + len {
                            bodies.push(text[h + 4..].to_string());
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            bodies
        });
        (base, handle)
    }

    fn form(body: &str) -> std::collections::HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    }

    const TWO_FACTOR: &str = r#"{"error":"invalid_grant","error_description":"Two factor required.","TwoFactorProviders2":{"0":null}}"#;
    const NEW_DEVICE: &str =
        r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
    const TOKEN: &str = r#"{"access_token":"a","refresh_token":"r","expires_in":60}"#;
    const EMAIL_ONLY: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"1":{"Email":"a***@b.c"}}}"#;
    const EMAIL_OR_TOTP: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"0":null,"1":{"Email":"a***@b.c"}}}"#;

    fn password_grant() -> Grant<'static> {
        Grant::Password {
            email: "a@b.c",
            hash: "h",
        }
    }

    #[tokio::test]
    async fn email_only_challenge_does_not_request_a_second_code() {
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", EMAIL_ONLY.into()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let input = Input::scripted(&["123456"]);
        let r = login_with_second_factor(&api, &env, &input, &password_grant(), &device).await;
        assert!(r.is_ok(), "{}", msg(r));
        let bodies = h.await.unwrap();
        assert_eq!(bodies.len(), 2);
        let last = form(&bodies[1]);
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("twoFactorProvider").map(String::as_str), Some("1"));
    }

    #[tokio::test]
    async fn email_resend_is_offered_on_a_later_round() {
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", EMAIL_ONLY.into()),
            ("400 Bad Request", EMAIL_ONLY.into()),
            ("200 OK", String::new()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let input = Input::scripted(&["111111", "yes", "222222"]);
        let r = login_with_second_factor(&api, &env, &input, &password_grant(), &device).await;
        assert!(r.is_ok(), "{}", msg(r));
        let bodies = h.await.unwrap();
        assert!(
            bodies[2].contains("masterPasswordHash"),
            "resend request expected"
        );
        assert_eq!(
            form(&bodies[3]).get("twoFactorToken").map(String::as_str),
            Some("222222")
        );
    }

    #[tokio::test]
    async fn email_picked_among_several_requests_the_code() {
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", EMAIL_OR_TOTP.into()),
            ("200 OK", String::new()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let input = Input::scripted(&["2", "123456"]);
        let r = login_with_second_factor(&api, &env, &input, &password_grant(), &device).await;
        assert!(r.is_ok(), "{}", msg(r));
        let bodies = h.await.unwrap();
        assert!(
            bodies[1].contains("masterPasswordHash"),
            "send request expected"
        );
        assert_eq!(
            form(&bodies[2]).get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
    }

    #[tokio::test]
    async fn two_factor_token_is_kept_for_new_device_round() {
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", TWO_FACTOR.into()),
            ("400 Bad Request", NEW_DEVICE.into()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let input = Input::scripted(&["123456", "999888"]);
        let grant = Grant::Password {
            email: "a@b.c",
            hash: "h",
        };
        login_with_second_factor(&api, &env, &input, &grant, &device)
            .await
            .unwrap_or_else(|_| panic!("login failed"));
        let bodies = h.await.unwrap();
        let last = form(&bodies[2]);
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("twoFactorProvider").map(String::as_str), Some("0"));
        assert_eq!(last.get("newDeviceOtp").map(String::as_str), Some("999888"));
    }

    #[tokio::test]
    async fn new_device_otp_is_kept_for_two_factor_round() {
        let (base, h) = fake_identity(vec![
            ("400 Bad Request", NEW_DEVICE.into()),
            ("400 Bad Request", TWO_FACTOR.into()),
            ("200 OK", TOKEN.into()),
        ])
        .await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let input = Input::scripted(&["999888", "123456"]);
        let grant = Grant::Sso {
            code: "c",
            verifier: "v",
            port: 8065,
        };
        login_with_second_factor(&api, &env, &input, &grant, &device)
            .await
            .unwrap_or_else(|_| panic!("login failed"));
        let bodies = h.await.unwrap();
        let last = form(&bodies[2]);
        assert_eq!(
            last.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("newDeviceOtp").map(String::as_str), Some("999888"));
    }

    #[tokio::test]
    async fn rounds_are_limited() {
        let responses = (0..MAX_SECOND_FACTOR_ROUNDS)
            .map(|_| ("400 Bad Request", NEW_DEVICE.to_string()))
            .collect();
        let (base, _h) = fake_identity(responses).await;
        let env = Environment::from_region(&Region::SelfHosted(base)).unwrap();
        let api = ApiClient::new(env.clone());
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let answers = vec!["1"; MAX_SECOND_FACTOR_ROUNDS];
        let input = Input::scripted(&answers);
        let grant = Grant::Password {
            email: "a@b.c",
            hash: "h",
        };
        let r = login_with_second_factor(&api, &env, &input, &grant, &device).await;
        assert_eq!(msg(r), "error: too many second-factor rounds");
    }
}
