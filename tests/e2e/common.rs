//! Runs the binary against `test_setup/` (see its README).
//!
//! Tests share postfix, dovecot and the qeddb, so everything a test creates
//! carries its own [`token`]: lists are named after it and receivers get it as
//! `+` extension. Each test runs its own binary on its own maildir, so it only
//! sees its own lists, although they all are in the same qeddb.

use sqlx::MySqlPool;
use std::fmt::{self, Debug, Display, Formatter};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const DOMAIN: &str = "qed-verein.de";
pub const LIST_DOMAIN: &str = "lists.qed-verein.de";
/// For private addresses. Reserved for examples, and mail never leaves the
/// test setup anyway.
pub const PRIVATE_DOMAIN: &str = "example.org";

#[derive(Debug, Clone, Copy)]
enum EnvVar {
    DbPort,
    SmtpPort,
    QueuePort,
    TimeoutSecs,
}

impl EnvVar {
    fn name(self) -> &'static str {
        match self {
            EnvVar::DbPort => "QEDLISTS_TEST_DB_PORT",
            EnvVar::SmtpPort => "QEDLISTS_TEST_SMTP_PORT",
            EnvVar::QueuePort => "QEDLISTS_TEST_QUEUE_PORT",
            EnvVar::TimeoutSecs => "QEDLISTS_TEST_TIMEOUT_SECS",
        }
    }

    fn default(self) -> &'static str {
        match self {
            EnvVar::DbPort => "3307",
            EnvVar::SmtpPort => "2525",
            EnvVar::QueuePort => "2580",
            EnvVar::TimeoutSecs => "5",
        }
    }

    /// The variable's value, or its default if it is not set
    fn get<T: std::str::FromStr>(self) -> T {
        let name = self.name();
        let value = std::env::var(name).unwrap_or_else(|_| self.default().to_string());
        value.parse().unwrap_or_else(|_| {
            panic!(
                "{name}={value:?} is not a valid {}",
                std::any::type_name::<T>()
            )
        })
    }
}

fn timeout() -> Duration {
    Duration::from_secs(EnvVar::TimeoutSecs.get())
}

/// Should be unique even beyond re-runs, case-insensitive, and not include any
/// special chars
pub fn token() -> String {
    format!("e2e{:016x}", rand::random::<u64>())
}

/// A person's private address. Like in reality, it is not on a QED domain.
pub fn address(local_part: &str, token: &str) -> String {
    format!("{local_part}+{token}@{PRIVATE_DOMAIN}")
}

/// The mailbox of [`address`]
pub fn mailbox(local_part: &str) -> PathBuf {
    maildir(PRIVATE_DOMAIN, local_part)
}

/// The mailbox of a QED address, like `webmaster@qed-verein.de`
pub fn qed_mailbox(local_part: &str) -> PathBuf {
    maildir(DOMAIN, local_part)
}

/// Where dovecot stores mail for `local_part[+ext]@domain`
fn maildir(domain: &str, local_part: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("test_setup/mail")
        .join(domain)
        .join(local_part)
}

fn database_url() -> String {
    let port: u16 = EnvVar::DbPort.get();
    format!("mysql://qedlists:test@127.0.0.1:{port}/qeddb")
}

fn smtp_url() -> String {
    let port: u16 = EnvVar::SmtpPort.get();
    format!("smtp://127.0.0.1:{port}")
}

/// postfix's SMTP on a Unix socket, see `test_setup/docker-compose.yml`
fn smtp_socket() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("test_setup/smtp-socket/smtp")
}

/// How the binary reaches postfix
#[derive(Debug, Clone, Copy)]
pub enum Smtp {
    Tcp,
    UnixSocket,
}

/// Whether the mail server still has an undelivered mail for `address`.
/// We only check case-insensitively if the address is somewhere in the
/// response, to minimize dependence on the exact format.
async fn queued_for(address: &str) -> bool {
    use tokio::io::AsyncReadExt;

    let port: u16 = EnvVar::QueuePort.get();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap_or_else(|e| {
            panic!("Cannot reach the queue port {port} ({e}), is test_setup running?")
        });
    let mut queue = String::new();
    stream.read_to_string(&mut queue).await.unwrap();
    queue.to_lowercase().contains(&address.to_lowercase())
}

pub async fn qeddb() -> MySqlPool {
    let url = database_url();
    MySqlPool::connect(&url).await.unwrap_or_else(|e| {
        panic!("Cannot reach the test qeddb at {url} ({e}), is test_setup running?")
    })
}

#[derive(Debug, Clone)]
pub struct Subscription {
    pub address: String,
    pub sender: bool,
    pub receiver: bool,
    pub moderator: bool,
}

impl Subscription {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            sender: false,
            receiver: false,
            moderator: false,
        }
    }

    pub fn sender(mut self) -> Self {
        self.sender = true;
        self
    }

    pub fn receiver(mut self) -> Self {
        self.receiver = true;
        self
    }

    pub fn moderator(mut self) -> Self {
        self.moderator = true;
        self
    }
}

pub async fn create_list(
    db: &MySqlPool,
    title: &str,
    kind: &str,
    moderation_state: &str,
    subscriptions: &[Subscription],
) -> u64 {
    create_named_list(db, title, kind, moderation_state, None, subscriptions).await
}

pub async fn create_named_list(
    db: &MySqlPool,
    title: &str,
    kind: &str,
    moderation_state: &str,
    display_name: Option<&str>,
    subscriptions: &[Subscription],
) -> u64 {
    let id = sqlx::query(
        "INSERT INTO mailinglists (kind, moderation_state, title, sender_display_name) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(kind)
    .bind(moderation_state)
    .bind(title)
    .bind(display_name)
    .execute(db)
    .await
    .unwrap()
    .last_insert_id();
    for s in subscriptions {
        sqlx::query(
            "INSERT INTO all_subscriptions \
             (mailinglist_id, email_address, as_sender, as_receiver, as_moderator) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&s.address)
        .bind(s.sender)
        .bind(s.receiver)
        .bind(s.moderator)
        .execute(db)
        .await
        .unwrap();
    }
    id
}

/// Manually creating a mail like dovecot would put it into the maildir
#[derive(Debug, Clone)]
pub struct Incoming {
    pub return_path: String,
    pub delivered_to: String,
    pub from: String,
    /// What rspamd would have written into `Authentication-Results`.
    pub dmarc: &'static str,
    pub subject: String,
    /// Further header lines, each ending with `\n`.
    pub extra_headers: String,
    pub body: String,
}

impl Incoming {
    pub fn new(from: &str, list: &str, subject: &str) -> Self {
        Self {
            return_path: from.into(),
            delivered_to: format!("{list}@{LIST_DOMAIN}"),
            from: from.into(),
            dmarc: "pass",
            subject: subject.into(),
            extra_headers: String::new(),
            body: "Hallo Liste!\n".into(),
        }
    }

    pub fn render(&self) -> String {
        // rspamd names the `From` domain it checked
        let from_domain = self.from.rsplit('@').next().unwrap().trim_end_matches('>');
        format!(
            "Return-Path: <{}>\n\
             Delivered-To: {}\n\
             Authentication-Results: mx.{DOMAIN}; dmarc={} header.from={from_domain}\n\
             From: {}\n\
             To: {}\n\
             Subject: {}\n\
             Message-ID: <{}@e2e.test>\n\
             {}\n\
             {}",
            self.return_path,
            self.delivered_to,
            self.dmarc,
            self.from,
            self.delivered_to,
            self.subject,
            token(),
            self.extra_headers,
            self.body,
        )
    }
}

/// The binary with its own maildir and state, killed on drop. Its files are
/// kept if the test fails, to look at the log.
pub struct Qedlists {
    child: Child,
    token: String,
    dir: PathBuf,
    pub maildir: PathBuf,
}

impl Qedlists {
    /// Prepares environment and starts the binary
    pub fn start(token: &str, lists: &[&str]) -> Self {
        Self::start_with(token, lists, Smtp::Tcp)
    }

    pub fn start_with(token: &str, lists: &[&str], smtp: Smtp) -> Self {
        let dir = std::env::temp_dir().join(format!("qedlists2-{token}"));
        let _ = std::fs::remove_dir_all(&dir);
        let maildir = dir.join("maildir");
        std::fs::create_dir_all(&maildir).unwrap();
        for list in lists {
            create_mailbox(&maildir, list);
        }
        let log = std::fs::File::create(dir.join("log")).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(&config, "").unwrap();
        let smtp = match smtp {
            Smtp::Tcp => ["--smtp-url".into(), smtp_url()],
            Smtp::UnixSocket => {
                let socket = smtp_socket();
                assert!(
                    socket.exists(),
                    "No socket at {socket:?}, is test_setup running?"
                );
                ["--smtp-socket".into(), socket.to_str().unwrap().to_string()]
            }
        };
        let database_url = database_url();
        let child = Command::new(env!("CARGO_BIN_EXE_russell-list"))
            // avoid picking up a stray config file
            .arg("--config")
            .arg(&config)
            .arg("--maildir")
            .arg(&maildir)
            .arg("--state-db")
            .arg(dir.join("state.sqlite"))
            .args(["--database-url", &database_url])
            .args(smtp)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .stdin(Stdio::null())
            .env("NO_COLOR", "1")
            .spawn()
            .unwrap();
        Self {
            child,
            token: token.to_string(),
            dir,
            maildir,
        }
    }

    pub fn deliver(&self, list: &str, mail: &Incoming) {
        let name = token();
        let tmp = self.maildir.join(list).join("tmp").join(&name);
        std::fs::write(&tmp, mail.render()).unwrap();
        std::fs::rename(&tmp, self.maildir.join(list).join("new").join(&name)).unwrap();
    }

    pub fn add_mailbox(&self, list: &str) {
        create_mailbox(&self.maildir, list);
    }

    pub fn list_folder(&self, list: &str, folder: &str) -> PathBuf {
        self.maildir.join(list).join(folder)
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    /// needle should be in the subject or body and unique
    pub async fn wait_for(
        &mut self,
        folders: &[PathBuf],
        needle: &str,
    ) -> Result<String, WaitError> {
        let start = Instant::now();
        let timeout = timeout();
        loop {
            if let Some(mail) = find(folders, needle) {
                return Ok(mail);
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(WaitError::Exited {
                    status,
                    log: self.log(),
                });
            }
            if start.elapsed() > timeout {
                return Err(WaitError::Timeout {
                    needle: needle.into(),
                    folders: folders.to_vec(),
                    log: self.log(),
                });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn wait_for_mail(
        &mut self,
        mailbox: &Path,
        needle: &str,
    ) -> Result<String, WaitError> {
        // The tested binary might be faster or slower than us with moving
        // from new to cur, so we check both.
        self.wait_for(&[mailbox.join("new"), mailbox.join("cur")], needle)
            .await
    }
}

pub enum WaitError {
    Timeout {
        needle: String,
        folders: Vec<PathBuf>,
        log: String,
    },
    Exited {
        status: ExitStatus,
        log: String,
    },
}

impl Display for WaitError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            WaitError::Timeout {
                needle,
                folders,
                log,
            } => write!(
                f,
                "No mail containing {needle:?} in {folders:?}. Log of qedlists2:\n{log}"
            ),
            WaitError::Exited { status, log } => {
                write!(f, "qedlists2 exited with {status}. Its log:\n{log}")
            }
        }
    }
}

/// Avoid escaping newlines in log with unwrap
impl Debug for WaitError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, f)
    }
}

impl std::error::Error for WaitError {}

fn create_mailbox(maildir: &Path, list: &str) {
    for folder in ["tmp", "new", "cur"] {
        std::fs::create_dir_all(maildir.join(list).join(folder)).unwrap();
    }
}

impl Drop for Qedlists {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub fn find(folders: &[PathBuf], needle: &str) -> Option<String> {
    folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .find(|content| contains(content, needle))
}

/// Also look into decoded message since encoded umlauts might be missed otherwise
fn contains(mail: &str, needle: &str) -> bool {
    if mail.contains(needle) {
        return true;
    }
    let Some(message) = mail_parser::MessageParser::default().parse(mail.as_bytes()) else {
        return false;
    };
    message.subject().is_some_and(|s| s.contains(needle))
        || message.body_text(0).is_some_and(|b| b.contains(needle))
}

pub fn from_address(mail: &str) -> String {
    mailboxes(mail, Field::From)
        .into_iter()
        .next()
        .expect("no From address")
        .1
}

#[derive(Debug, Clone, Copy)]
pub enum Field {
    From,
    To,
    ReplyTo,
}

pub fn mailboxes(mail: &str, field: Field) -> Vec<(Option<String>, String)> {
    let message = parse(mail);
    let list = match field {
        Field::From => message.from(),
        Field::To => message.to(),
        Field::ReplyTo => message.reply_to(),
    };
    list.map(|list| {
        list.mailboxes()
            .map(|m| {
                (
                    m.name().map(str::to_string),
                    m.address().unwrap_or_default().into(),
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The raw value of the first header called `name`, unfolded and trimmed.
pub fn header(mail: &str, name: &'static str) -> Option<String> {
    let message = parse(mail);
    let header = message
        .headers()
        .all(mail_parser::HeaderName::from(name))
        .next()?;
    let value = String::from_utf8_lossy(header.raw_value()).into_owned();
    Some(value.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn subject(mail: &str) -> Option<String> {
    parse(mail).subject().map(str::to_string)
}

pub fn body(mail: &str) -> Option<String> {
    parse(mail).body_text(0).map(|body| body.into_owned())
}

fn parse(mail: &str) -> mail_parser::Message<'_> {
    mail_parser::MessageParser::default()
        .parse(mail.as_bytes())
        .expect("not a mail")
}

impl Qedlists {
    /// Asserts that [`address`]`(local_part, token)` gets no mail containing `needle`.
    pub async fn assert_no_mail(&mut self, local_part: &str, needle: &str) {
        let address = address(local_part, &self.token);
        let start = Instant::now();
        let timeout = timeout();
        loop {
            if !self.unhandled() && !queued_for(&address).await {
                break;
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("qedlists2 exited with {status}. Its log:\n{}", self.log());
            }
            if start.elapsed() > timeout {
                panic!(
                    "Mails are still unhandled or queued for {address}. Log of qedlists2:\n{}",
                    self.log()
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mailbox = mailbox(local_part);
        if let Some(mail) = find(&[mailbox.join("new"), mailbox.join("cur")], needle) {
            panic!("Unexpected mail in {mailbox:?}:\n{mail}");
        }
    }

    /// Whether a mail is waiting in the `new` folder of any list
    fn unhandled(&self) -> bool {
        std::fs::read_dir(&self.maildir)
            .unwrap()
            .flatten()
            .filter_map(|list| std::fs::read_dir(list.path().join("new")).ok())
            .any(|mut new| new.next().is_some())
    }
}
