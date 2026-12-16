//! `qv-probe`: tries Bitwarden logins against a real server and reports only what worked.
//!
//! Output rules: never print secrets, tokens, codes, item names or the email. Stdout carries
//! the result lines (or `error: <Variant>`); prompts and warnings go to stderr.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use quickvault_core::account::{
    Account, AccountManager, LoginDone, LoginFlow, LoginStep, SystemClock,
};
use quickvault_core::api::identity::{TokenResponse, TwoFactorProvider};
use quickvault_core::api::sync::CipherRaw;
use quickvault_core::api::{ApiClient, Environment, Region};
use quickvault_core::crypto::{derive_master_key_async, Kdf, MasterKey};
use quickvault_core::device::{ClientId, DeviceIdentity};
use quickvault_core::session::KeyChain;
use quickvault_core::store::{load_or_create_device_at, AccountStore};
use quickvault_core::vault::Context;
use quickvault_core::Error;
use url::Url;
use zeroize::Zeroizing;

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

/// The probe's own device file (`QV_PROBE_DEVICE_FILE` or `probe-device.json`, not the
/// app's `device.json`), read and written by the core's `load_or_create_device_at`: the
/// stored id is kept when `--client` changes, the file holds only `id` and `client_id`,
/// mode 0600. A file that cannot be written gives a random id for this run.
fn load_device_at(path: Option<&Path>, client: ClientId) -> DeviceIdentity {
    let Some(path) = path else {
        return DeviceIdentity::new_random(client);
    };
    let stored_client = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["client_id"].as_str().map(str::to_owned));
    match load_or_create_device_at(path, client) {
        Ok(device) => {
            if stored_client.is_some_and(|c| c != client.as_str()) {
                eprintln!("device: same device id, client id now {}", client.as_str());
            }
            device
        }
        Err(e) => {
            eprintln!("warning: could not save device file: {e}");
            DeviceIdentity::new_random(client)
        }
    }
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

/// Picks one of the supported providers of the step (the core filtered them already).
fn pick_provider(
    input: &Input,
    supported: &[TwoFactorProvider],
) -> Result<TwoFactorProvider, Fail> {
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

/// On a self-hosted server the WebAuthn result passes through bitwarden.com: the
/// connector's `https` callback host (`appLinkHost`) follows the vault host, and a host
/// that is not a Bitwarden cloud host falls back to bitwarden.com. Ask before that; only
/// a typed `yes` goes on.
fn webauthn_consent(input: &Input, self_hosted: bool) -> Result<(), Fail> {
    if !self_hosted {
        return Ok(());
    }
    eprintln!("warning: on a self-hosted server, the security-key result passes through");
    eprintln!("warning: bitwarden.com in your browser (in the page address).");
    match input.line("Type yes to go on: ") {
        Ok(answer) if answer == "yes" => Ok(()),
        _ => Err(fail("error: webauthn declined")),
    }
}

// ---- login flow ----

/// Gets the token for the chosen provider: a typed code, or for Duo and WebAuthn the
/// address the browser ends on, pasted back (read without echo: it holds the code).
/// `email_prompts` counts earlier email-code prompts of this login.
async fn second_factor_token(
    flow: &mut LoginFlow,
    input: &Input,
    provider: TwoFactorProvider,
    step: &LoginStep,
    email_prompts: usize,
) -> Result<Zeroizing<String>, Fail> {
    let LoginStep::NeedsTwoFactor {
        email_sent_by_server,
        self_hosted_webauthn,
        ..
    } = *step
    else {
        return Err(fail("error: unexpected login step"));
    };
    match provider {
        TwoFactorProvider::Email => {
            // When Email is the only provider, the server mails a code together with the
            // challenge (Bitwarden and Vaultwarden). Asking again would send a second
            // code, so the first prompt only waits for it. Later rounds offer a resend.
            if email_prompts == 0 && email_sent_by_server {
                eprintln!("two-factor: the server sent a code to your email.");
            } else if email_prompts == 0 {
                flow.send_email_code().await?;
                eprintln!("two-factor: a code was sent to your email.");
            } else if input.line("Send a new email code? (yes/no): ")? == "yes" {
                flow.send_email_code().await?;
                eprintln!("two-factor: a new code was sent to your email.");
            }
            input.secret("Two-factor code: ")
        }
        TwoFactorProvider::Duo | TwoFactorProvider::OrganizationDuo => {
            let url = flow.duo_url(provider)?;
            open_in_browser(&url)?;
            eprintln!("duo: finish the Duo prompt in the browser.");
            eprintln!("duo: then copy the full address of the page it lands on.");
            let pasted = input.secret("Paste the address (not echoed): ")?;
            Ok(LoginFlow::parse_duo_result(&pasted)?)
        }
        TwoFactorProvider::WebAuthn => {
            let url = flow.webauthn_url()?;
            webauthn_consent(input, self_hosted_webauthn)?;
            open_in_browser(&url)?;
            eprintln!("webauthn: click the button and use the security key in the browser.");
            eprintln!("webauthn: then copy the full address of the page it lands on.");
            let pasted = input.secret("Paste the address (not echoed): ")?;
            Ok(LoginFlow::parse_webauthn_result(&pasted)?)
        }
        _ => input.secret("Two-factor code: "),
    }
}

/// Answers the steps of the core login flow from the terminal until it is done.
async fn drive(flow: &mut LoginFlow, input: &Input, first: LoginStep) -> Result<(), Fail> {
    let mut step = first;
    let mut email_prompts = 0;
    loop {
        step = match step {
            LoginStep::Done => return Ok(()),
            LoginStep::NeedsTwoFactor { ref providers, .. } => {
                let provider = pick_provider(input, providers)?;
                let token =
                    second_factor_token(flow, input, provider, &step, email_prompts).await?;
                if provider == TwoFactorProvider::Email {
                    email_prompts += 1;
                }
                flow.submit_two_factor(provider, token).await?
            }
            LoginStep::NeedsNewDeviceCode => {
                let code = input.secret("New device verification code (from email): ")?;
                flow.submit_new_device_code(code).await?
            }
            LoginStep::NeedsMasterPassword => {
                let password = input.secret("Master password (to decrypt): ")?;
                flow.submit_master_password(password).await?
            }
        };
    }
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
    manager.add(account)?;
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
        // The KDF runs without a borrow of the manager, as the app does it.
        let params = manager.unlock_params(info.id)?;
        let mk = derive_master_key_async(password, params.email, params.kdf).await?;
        manager.unlock_with_master_key(info.id, &mk)?;
        let c = manager.item_counts(info.id)?;
        items += c.usable;
        counts.push(c);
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
        let item = manager.item(hit.id)?;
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

/// Prints the result lines and, with `--save`, writes the account into the store.
async fn report_and_save(
    api: &ApiClient,
    region: &Region,
    device: &DeviceIdentity,
    root: Option<PathBuf>,
    done: LoginDone,
) -> Result<(), Fail> {
    finish(api, &done.token, &done.master_key, &done.kdf).await?;
    match root {
        Some(root) => {
            save_account(
                root,
                api,
                region,
                device,
                &done.email,
                done.kdf,
                &done.master_key,
                done.token,
            )
            .await
        }
        None => Ok(()),
    }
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
    let api = ApiClient::new(env);
    let device = load_device_at(device_file_path().as_deref(), client_id_of(cli.client));
    let mut flow = LoginFlow::new(region.clone(), device.clone())?;
    let save_root = |save: bool| -> Result<Option<PathBuf>, Fail> {
        save.then(|| store_root(cli.store.as_deref())).transpose()
    };

    let root = match cli.command {
        Command::Search { .. } => unreachable!("handled above"),
        Command::LoginPassword { email, save } => {
            let root = save_root(save)?;
            let password = input.secret("Master password: ")?;
            let step = flow.start_password(&email, password).await?;
            drive(&mut flow, &input, step).await?;
            root
        }
        Command::LoginApikey { save } => {
            let root = save_root(save)?;
            let client_id = input.line("API key client_id (user.<uuid>): ")?;
            let secret = input.secret("API key client_secret: ")?;
            let step = flow.start_api_key(&client_id, secret).await?;
            drive(&mut flow, &input, step).await?;
            root
        }
        Command::LoginSso { org, email, save } => {
            let root = save_root(save)?;
            let url = flow.start_sso(&org, email.as_deref()).await?;
            eprintln!(
                "sso: opening the web vault; waiting on http://localhost:{}",
                flow.sso_port().unwrap_or_default()
            );
            open_in_browser(&url)?;
            let step = flow.wait_sso().await;
            if flow.sso_callback_received() {
                eprintln!("sso: callback received");
            }
            let step = step?;
            drive(&mut flow, &input, step).await?;
            root
        }
    };
    report_and_save(&api, &region, &device, root, flow.into_done()?).await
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
    fn pick_provider_cases() {
        use TwoFactorProvider::*;
        // One supported provider: no question asked.
        let input = Input::scripted(&[]);
        assert_eq!(
            pick_provider(&input, &[Authenticator]).unwrap(),
            Authenticator
        );
        // Several: a menu.
        let input = Input::scripted(&["2"]);
        assert_eq!(
            pick_provider(&input, &[Authenticator, Email]).unwrap(),
            Email
        );
        let input = Input::scripted(&["3"]);
        assert_eq!(
            msg(pick_provider(&input, &[Authenticator, Email])),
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
    fn webauthn_on_self_hosted_needs_typed_yes() {
        // Cloud: no question.
        assert!(webauthn_consent(&Input::scripted(&[]), false).is_ok());
        // Self-hosted: only an exact `yes` goes on.
        assert!(webauthn_consent(&Input::scripted(&["yes"]), true).is_ok());
        for answer in [&["no"][..], &["y"], &["YES please"], &[]] {
            assert_eq!(
                msg(webauthn_consent(&Input::scripted(answer), true)),
                "error: webauthn declined"
            );
        }
    }

    // ---- the prompts of the core login flow, against a scripted local server ----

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

    const PRELOGIN: &str = r#"{"kdf":0,"kdfIterations":5000}"#;
    const TWO_FACTOR: &str = r#"{"error":"invalid_grant","error_description":"Two factor required.","TwoFactorProviders2":{"0":null}}"#;
    const NEW_DEVICE: &str =
        r#"{"error":"invalid_grant","error_description":"New device verification required."}"#;
    const TOKEN: &str = r#"{"access_token":"a","refresh_token":"r","expires_in":60}"#;
    const EMAIL_ONLY: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"1":{"Email":"a***@b.c"}}}"#;
    const EMAIL_OR_TOTP: &str =
        r#"{"error":"invalid_grant","TwoFactorProviders2":{"0":null,"1":{"Email":"a***@b.c"}}}"#;

    /// Runs a password login through the probe prompts. `responses` follow the prelogin.
    async fn password_login(
        responses: Vec<(&'static str, String)>,
        answers: &[&str],
    ) -> (Result<(), Fail>, Vec<String>) {
        let mut all = vec![("200 OK", PRELOGIN.to_string())];
        all.extend(responses);
        let (base, h) = fake_identity(all).await;
        let device = DeviceIdentity::new_random(ClientId::Cli);
        let mut flow = LoginFlow::new(Region::SelfHosted(base), device).unwrap();
        let input = Input::scripted(answers);
        let r = match flow
            .start_password("a@b.c", Zeroizing::new("pw".into()))
            .await
        {
            Ok(step) => drive(&mut flow, &input, step).await,
            Err(e) => Err(e.into()),
        };
        // The prelogin body is dropped: indexes match the login requests.
        let mut bodies = h.await.unwrap();
        bodies.remove(0);
        (r, bodies)
    }

    #[tokio::test]
    async fn email_only_challenge_does_not_request_a_second_code() {
        let (r, bodies) = password_login(
            vec![
                ("400 Bad Request", EMAIL_ONLY.into()),
                ("200 OK", TOKEN.into()),
            ],
            &["123456"],
        )
        .await;
        assert!(r.is_ok(), "{}", msg(r));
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
        let (r, bodies) = password_login(
            vec![
                ("400 Bad Request", EMAIL_ONLY.into()),
                ("400 Bad Request", EMAIL_ONLY.into()),
                ("200 OK", String::new()),
                ("200 OK", TOKEN.into()),
            ],
            &["111111", "yes", "222222"],
        )
        .await;
        assert!(r.is_ok(), "{}", msg(r));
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
        let (r, bodies) = password_login(
            vec![
                ("400 Bad Request", EMAIL_OR_TOTP.into()),
                ("200 OK", String::new()),
                ("200 OK", TOKEN.into()),
            ],
            &["2", "123456"],
        )
        .await;
        assert!(r.is_ok(), "{}", msg(r));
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
        let (r, bodies) = password_login(
            vec![
                ("400 Bad Request", TWO_FACTOR.into()),
                ("400 Bad Request", NEW_DEVICE.into()),
                ("200 OK", TOKEN.into()),
            ],
            &["123456", "999888"],
        )
        .await;
        assert!(r.is_ok(), "{}", msg(r));
        let last = form(&bodies[2]);
        assert_eq!(
            last.get("twoFactorToken").map(String::as_str),
            Some("123456")
        );
        assert_eq!(last.get("twoFactorProvider").map(String::as_str), Some("0"));
        assert_eq!(last.get("newDeviceOtp").map(String::as_str), Some("999888"));
    }

    #[tokio::test]
    async fn rounds_are_limited() {
        let rounds = quickvault_core::account::login::MAX_SECOND_FACTOR_ROUNDS;
        let responses = (0..rounds)
            .map(|_| ("400 Bad Request", NEW_DEVICE.to_string()))
            .collect();
        let answers = vec!["1"; rounds];
        let (r, bodies) = password_login(responses, &answers).await;
        assert_eq!(msg(r), "error: Protocol(too many second-factor rounds)");
        assert_eq!(bodies.len(), rounds);
    }
}
