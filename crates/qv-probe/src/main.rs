//! `qv-probe`: tries Bitwarden logins against a real server and reports only what worked.
//!
//! Output rules: never print secrets, tokens, item names or the email. Stdout carries the
//! result lines (or `error: <Variant>`); prompts and warnings go to stderr.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use quickvault_core::api::identity::{SecondFactor, TokenResponse, TwoFactorProvider};
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key_async, Kdf, MasterKey};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::session::KeyChain;
use quickvault_core::Error;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(name = "qv-probe", about = "Try Bitwarden logins; prints no secrets")]
struct Cli {
    /// `us`, `eu`, or the URL of a self-hosted server
    #[arg(long, value_parser = parse_server)]
    server: Region,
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

#[derive(Subcommand)]
enum Command {
    /// Email and master password (read from the terminal, not echoed)
    LoginPassword {
        #[arg(long)]
        email: String,
    },
    /// Personal API key (client id and secret read from the terminal)
    LoginApikey,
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

/// True for `http://` URLs whose host is not a loopback address.
fn is_insecure_remote(url: &Url) -> bool {
    use url::Host;
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(Host::Domain(d)) => !(d == "localhost" || d.ends_with(".localhost")),
        Some(Host::Ipv4(ip)) => !ip.is_loopback(),
        Some(Host::Ipv6(ip)) => !ip.is_loopback(),
        None => false,
    }
}

/// The variant name only: error text could hold server messages.
fn error_line(e: &Error) -> String {
    match e {
        Error::Server { status, .. } => format!("error: Server({status})"),
        Error::Crypto(_) => "error: Crypto".into(),
        Error::InvalidEncString(_) => "error: InvalidEncString".into(),
        Error::MacMismatch => "error: MacMismatch".into(),
        Error::UnsupportedEncType(_) => "error: UnsupportedEncType".into(),
        Error::InvalidCredentials => "error: InvalidCredentials".into(),
        Error::NewDeviceVerificationRequired => "error: NewDeviceVerificationRequired".into(),
        Error::TwoFactorRequired(_) => "error: TwoFactorRequired".into(),
        Error::RateLimited => "error: RateLimited".into(),
        Error::Network(_) => "error: Network".into(),
        Error::Sso(_) => "error: Sso".into(),
    }
}

// ---- input ----

/// Reads secrets and answers. `QV_PROBE_STDIN=1` reads line by line from stdin (tests);
/// otherwise secrets come from the terminal without echo.
struct Input {
    from_stdin: bool,
}

impl Input {
    fn new() -> Input {
        Input {
            from_stdin: std::env::var("QV_PROBE_STDIN").as_deref() == Ok("1"),
        }
    }

    fn prompt(text: &str) {
        eprint!("{text}");
        let _ = std::io::stderr().flush();
    }

    fn secret(&self, text: &str) -> Result<Zeroizing<String>, Error> {
        Self::prompt(text);
        let read = if self.from_stdin {
            // The replacement takes an owned reader and could swallow later lines;
            // this one borrows the shared stdin buffer, which test mode needs.
            #[allow(deprecated)]
            rpassword::read_password_from_bufread(&mut std::io::stdin().lock())
        } else {
            rpassword::read_password()
        };
        match read {
            Ok(s) if !s.is_empty() => Ok(Zeroizing::new(s)),
            _ => Err(Error::Crypto("no input")),
        }
    }

    /// A non-secret answer (menu choice, client id), echoed normally.
    fn line(&self, text: &str) -> Result<String, Error> {
        Self::prompt(text);
        let mut s = String::new();
        match std::io::stdin().lock().read_line(&mut s) {
            Ok(n) if n > 0 => Ok(s.trim().to_string()),
            _ => Err(Error::Crypto("no input")),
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
/// The file holds only `id` and `client_id`.
fn load_device(client: ClientId) -> DeviceIdentity {
    let mut device = DeviceIdentity::new_random(client);
    let Some(path) = device_file_path() else {
        return device;
    };
    let stored = std::fs::read_to_string(&path)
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
    if stored_id.is_none() || stored_client.as_deref() != Some(client.as_str()) {
        if let Err(e) = save_device(&path, &device) {
            eprintln!("warning: could not save device file: {e}");
        }
    }
    device
}

fn save_device(path: &std::path::Path, device: &DeviceIdentity) -> std::io::Result<()> {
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
    f.write_all(body.to_string().as_bytes())?;
    // `mode` applies only to new files.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

// ---- login flow ----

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

/// Fails with a printable message when the probe cannot handle any offered provider.
fn pick_provider(
    input: &Input,
    providers: &[TwoFactorProvider],
) -> Result<TwoFactorProvider, Fail> {
    let supported: Vec<TwoFactorProvider> = providers
        .iter()
        .copied()
        .filter(|p| {
            matches!(
                p,
                TwoFactorProvider::Authenticator | TwoFactorProvider::Email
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
        .ok_or(Fail::Message("error: invalid choice".into()))
}

enum Fail {
    Core(Error),
    Message(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Core(e)
    }
}

/// Password grant with the 2FA and new-device retries.
async fn password_login(
    api: &ApiClient,
    input: &Input,
    email: &str,
    hash: &str,
    device: &DeviceIdentity,
) -> Result<TokenResponse, Fail> {
    let mut second: Option<SecondFactor> = None;
    for _ in 0..4 {
        match api
            .login_password(email, hash, device, second.as_ref())
            .await
        {
            Ok(t) => return Ok(t),
            Err(Error::TwoFactorRequired(challenge)) => {
                let provider = pick_provider(input, &challenge.providers)?;
                if provider == TwoFactorProvider::Email {
                    api.send_email_login_code(email, hash, device).await?;
                }
                let code = input.secret("Two-factor code: ")?;
                second = Some(SecondFactor::TwoFactor {
                    provider,
                    token: code.to_string(),
                    remember: false,
                });
            }
            Err(Error::NewDeviceVerificationRequired) => {
                let otp = input.secret("New device verification code (from email): ")?;
                second = Some(SecondFactor::NewDeviceOtp(otp.to_string()));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(Fail::Core(Error::InvalidCredentials))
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

/// Syncs, decrypts the user key and prints the success lines.
async fn finish(
    api: &ApiClient,
    token: &TokenResponse,
    master_key: &MasterKey,
    kdf: &Kdf,
) -> Result<(), Fail> {
    let sync = api.sync(&token.access_token).await?;
    let protected = token.key.as_ref().unwrap_or(&sync.profile.key);
    let user_key = master_key.decrypt_user_key(protected)?;
    let chain = KeyChain::build(user_key, &sync.profile)?;
    let first = sync.ciphers.first().map(|c| {
        chain
            .key_for(c)
            .and_then(|k| c.name.decrypt_to_string(&k))
            .is_ok()
    });
    println!("login: ok");
    println!("kdf: {}", describe_kdf(kdf));
    println!("user key: decrypted");
    println!("orgs: {}", sync.profile.organizations.len());
    println!("ciphers: {}", sync.ciphers.len());
    match first {
        Some(true) => println!("first cipher name decrypted: yes"),
        Some(false) => println!("first cipher name decrypted: no"),
        None => println!("first cipher name decrypted: n/a (no ciphers)"),
    }
    println!("skipped ciphers: {}", sync.skipped_ciphers);
    println!("failed orgs: {}", chain.failed_orgs().len());
    Ok(())
}

async fn run(cli: Cli) -> Result<(), Fail> {
    let env = Environment::from_region(&cli.server);
    if is_insecure_remote(&env.identity) {
        eprintln!("warning: http:// server is not local; credentials travel unencrypted");
    }
    let api = ApiClient::new(env);
    let device = load_device(client_id_of(cli.client));
    let input = Input::new();

    match cli.command {
        Command::LoginPassword { email } => {
            let password = input.secret("Master password: ")?;
            let kdf = api.prelogin(&email).await?;
            let mk = derive_master_key_async(password.clone(), email.clone(), kdf.clone()).await?;
            let hash = mk.password_hash(&password);
            let token = password_login(&api, &input, &email, &hash, &device).await?;
            let kdf = token.kdf.clone().unwrap_or(kdf);
            finish(&api, &token, &mk, &kdf).await
        }
        Command::LoginApikey => {
            let client_id = input.line("API key client_id (user.<uuid>): ")?;
            let secret = input.secret("API key client_secret: ")?;
            let password = input.secret("Master password (to decrypt): ")?;
            let token = api.login_api_key(&client_id, &secret, &device).await?;
            let sync = api.sync(&token.access_token).await?;
            let email = sync.profile.email.clone();
            let kdf = api.prelogin(&email).await?;
            let mk = derive_master_key_async(password, email, kdf.clone()).await?;
            finish(&api, &token, &mk, &kdf).await
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(fail) => {
            match fail {
                Fail::Core(e) => println!("{}", error_line(&e)),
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
    fn insecure_remote_detection() {
        let u = |s: &str| s.parse::<Url>().unwrap();
        assert!(is_insecure_remote(&u("http://example.org")));
        assert!(is_insecure_remote(&u("http://192.0.2.1:8000")));
        assert!(!is_insecure_remote(&u("http://127.0.0.1:8099")));
        assert!(!is_insecure_remote(&u("http://localhost")));
        assert!(!is_insecure_remote(&u("http://[::1]:80")));
        assert!(!is_insecure_remote(&u("https://example.org")));
    }

    #[test]
    fn error_lines() {
        assert_eq!(error_line(&Error::RateLimited), "error: RateLimited");
        assert_eq!(
            error_line(&Error::Server {
                status: 502,
                message: "secret-ish".into()
            }),
            "error: Server(502)"
        );
    }
}
