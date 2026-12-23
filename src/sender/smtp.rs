//! Our own SMTP transaction on top of lettre's connection, because lettre's
//! transport does not say which recipients the server refused, nor whether
//! for now or for good.

use lettre::address::Address;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, AsyncTokioStream, Tls, TlsParameters};
use lettre::transport::smtp::commands::{Data, Mail, Rcpt, Rset};
use lettre::transport::smtp::extension::{ClientId, Extension, MailBodyParameter, MailParameter};
use lettre::transport::smtp::response::{Response, Severity};
use lettre::transport::smtp::{Error as LettreError, SMTP_PORT, SUBMISSION_PORT, SUBMISSIONS_PORT};
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::UnixStream;

/// lettre's default for connecting.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// RFC 5321, section 4.5.3.2: at least 5 minutes for most replies, 10 for
/// the one after the mail content. lettre's connection has no timeout for
/// replies at all, so a hanging server would block all lists.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const DATA_END_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Where and how to connect to the SMTP server.
#[derive(Debug, Clone)]
pub enum Connector {
    Tcp {
        host: String,
        port: u16,
        tls: Tls,
        credentials: Option<Credentials>,
        hello_name: ClientId,
    },
    /// No TLS or login: who may connect is up to the permissions of the socket.
    Unix(PathBuf),
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectorError {
    #[error("Invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("No host in the URL")]
    NoHost,
    #[error("Unknown scheme {scheme:?} or tls parameter {tls:?}")]
    Unsupported { scheme: String, tls: Option<String> },
    #[error("Invalid credentials: {0}")]
    Credentials(#[from] std::str::Utf8Error),
    #[error("TLS: {0}")]
    Tls(#[from] LettreError),
}

#[derive(Debug, thiserror::Error)]
pub enum SmtpError {
    /// From lettre: a reply of the server, or a problem with the connection.
    #[error(transparent)]
    Lettre(#[from] LettreError),
    #[error("Could not connect to {path:?}: {error}")]
    Connect {
        path: PathBuf,
        #[source]
        error: std::io::Error,
    },
    #[error("No answer from the SMTP server within {0:?}")]
    Timeout(Duration),
    /// Nothing a retry changes.
    #[error("{0}")]
    Unsupported(String),
}

impl SmtpError {
    /// Whether the server answered (`4xx` or `5xx`), after which the
    /// connection is still in a known state. After anything else (network,
    /// timeout, a reply we do not understand) it is broken.
    pub fn is_reply(&self) -> bool {
        self.is_transient() || self.is_permanent_reply()
    }

    /// A `4xx` reply.
    pub fn is_transient(&self) -> bool {
        matches!(self, SmtpError::Lettre(e) if e.is_transient())
    }

    fn is_permanent_reply(&self) -> bool {
        matches!(self, SmtpError::Lettre(e) if e.is_permanent())
    }

    /// Whether trying again cannot help.
    pub fn is_permanent(&self) -> bool {
        self.is_permanent_reply() || matches!(self, SmtpError::Unsupported(_))
    }
}

impl Connector {
    /// Accepts the same URLs as lettre's `AsyncSmtpTransport::from_url`:
    /// `smtp://host[:port]` without TLS, `?tls=required` or
    /// `?tls=opportunistic` for STARTTLS, `smtps://` for implicit TLS,
    /// optionally `user:password@` and a path as the name for `EHLO`.
    pub fn from_url(url: &str) -> Result<Self, ConnectorError> {
        let url = url::Url::parse(url)?;
        let host = url.host_str().ok_or(ConnectorError::NoHost)?.to_string();
        let tls_param = url
            .query_pairs()
            .find(|(key, _)| key == "tls")
            .map(|(_, value)| value.into_owned());
        let params = || TlsParameters::new(host.clone());
        let (default_port, tls) = match (url.scheme(), tls_param.as_deref()) {
            ("smtp", None) => (SMTP_PORT, Tls::None),
            ("smtp", Some("required")) => (SUBMISSION_PORT, Tls::Required(params()?)),
            ("smtp", Some("opportunistic")) => (SUBMISSION_PORT, Tls::Opportunistic(params()?)),
            ("smtps", _) => (SUBMISSIONS_PORT, Tls::Wrapper(params()?)),
            (scheme, _) => {
                return Err(ConnectorError::Unsupported {
                    scheme: scheme.to_string(),
                    tls: tls_param,
                });
            }
        };
        let hello_name = match url.path().trim_matches('/') {
            "" => ClientId::default(),
            name => ClientId::Domain(name.to_string()),
        };
        let decode = |s: &str| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8()
                .map(|s| s.into_owned())
        };
        let credentials = match url.password() {
            Some(password) => Some(Credentials::new(decode(url.username())?, decode(password)?)),
            None => None,
        };
        Ok(Connector::Tcp {
            port: url.port().unwrap_or(default_port),
            host,
            tls,
            credentials,
            hello_name,
        })
    }

    pub async fn connect(&self) -> Result<AsyncSmtpConnection, SmtpError> {
        match self {
            Connector::Tcp {
                host,
                port,
                tls,
                credentials,
                hello_name,
            } => {
                let wrapper = match tls {
                    Tls::Wrapper(params) => Some(params.clone()),
                    _ => None,
                };
                let mut connection = AsyncSmtpConnection::connect_tokio1(
                    (host.as_str(), *port),
                    Some(CONNECT_TIMEOUT),
                    hello_name,
                    wrapper,
                    None,
                )
                .await?;
                match tls {
                    Tls::Opportunistic(params) if connection.can_starttls() => {
                        timed(
                            REPLY_TIMEOUT,
                            connection.starttls(params.clone(), hello_name),
                        )
                        .await?
                    }
                    Tls::Required(params) => {
                        timed(
                            REPLY_TIMEOUT,
                            connection.starttls(params.clone(), hello_name),
                        )
                        .await?
                    }
                    _ => {}
                }
                if let Some(credentials) = credentials {
                    let mechanisms = [Mechanism::Plain, Mechanism::Login];
                    timed(REPLY_TIMEOUT, connection.auth(&mechanisms, credentials)).await?;
                }
                Ok(connection)
            }
            Connector::Unix(path) => {
                let stream = timed(CONNECT_TIMEOUT, async {
                    UnixStream::connect(path)
                        .await
                        .map_err(|error| SmtpError::Connect {
                            path: path.clone(),
                            error,
                        })
                })
                .await?;
                let stream: Box<dyn AsyncTokioStream> = Box::new(UnixSocket(stream));
                timed(
                    REPLY_TIMEOUT,
                    AsyncSmtpConnection::connect_with_transport(stream, &ClientId::default()),
                )
                .await
            }
        }
    }
}

/// What the server answered to each recipient of a transaction, by index.
#[derive(Debug, Default)]
pub struct Recipients {
    /// Got the mail.
    pub accepted: Vec<usize>,
    /// Refused for now (`4xx`).
    pub deferred: Vec<(usize, SmtpError)>,
    /// Refused for good (`5xx`).
    pub refused: Vec<(usize, SmtpError)>,
}

/// Sends `message` to everyone in `to` the server accepts. Without an error,
/// the message reached [`Recipients::accepted`]. An error means it reached
/// nobody of `to`. After an SMTP reply, the connection can be used for the
/// next transaction, otherwise (see [`SmtpError::is_reply`]) it is broken.
pub async fn transaction(
    connection: &mut AsyncSmtpConnection,
    from: Option<&Address>,
    to: &[Address],
    message: &[u8],
) -> Result<Recipients, SmtpError> {
    // The same as lettre's own `send`.
    let mut parameters = vec![];
    let non_ascii = from
        .into_iter()
        .chain(to)
        .any(|a| !AsRef::<str>::as_ref(a).is_ascii());
    if non_ascii {
        if !connection
            .server_info()
            .supports_feature(Extension::SmtpUtfEight)
        {
            return Err(SmtpError::Unsupported(
                "Envelope contains non-ascii chars but server does not support SMTPUTF8".into(),
            ));
        }
        parameters.push(MailParameter::SmtpUtfEight);
    }
    if !message.is_ascii() {
        if !connection
            .server_info()
            .supports_feature(Extension::EightBitMime)
        {
            return Err(SmtpError::Unsupported(
                "Message contains non-ascii chars but server does not support 8BITMIME".into(),
            ));
        }
        parameters.push(MailParameter::Body(MailBodyParameter::EightBitMime));
    }

    let mail = Mail::new(from.cloned(), parameters);
    let mail = timed(REPLY_TIMEOUT, connection.command(mail)).await;
    reset_on_reply(connection, mail).await?;

    let mut recipients = Recipients::default();
    for (index, address) in to.iter().enumerate() {
        let rcpt = connection.command(Rcpt::new(address.clone(), vec![]));
        match timed(REPLY_TIMEOUT, rcpt).await {
            Ok(_) => recipients.accepted.push(index),
            Err(e) if e.is_transient() => recipients.deferred.push((index, e)),
            Err(e) if e.is_reply() => recipients.refused.push((index, e)),
            Err(e) => return Err(e),
        }
    }
    if recipients.accepted.is_empty() {
        reset(connection).await?;
        return Ok(recipients);
    }

    let data = timed(REPLY_TIMEOUT, connection.command(Data)).await;
    let data = reset_on_reply(connection, data).await?;
    if data.code().severity != Severity::PositiveIntermediate {
        // lettre does the same: the connection is out of sync.
        return Err(SmtpError::Unsupported(format!(
            "Unexpected reply to DATA: {data:?}"
        )));
    }
    timed(DATA_END_TIMEOUT, connection.message(message)).await?;
    Ok(recipients)
}

/// A refusal leaves a transaction open on the server, which the next one
/// must not inherit.
async fn reset_on_reply(
    connection: &mut AsyncSmtpConnection,
    result: Result<Response, SmtpError>,
) -> Result<Response, SmtpError> {
    if let Err(e) = &result
        && e.is_reply()
        && let Err(reset_error) = reset(connection).await
    {
        tracing::warn!("Could not reset the SMTP transaction: {reset_error}");
    }
    result
}

async fn reset(connection: &mut AsyncSmtpConnection) -> Result<(), SmtpError> {
    timed(REPLY_TIMEOUT, connection.command(Rset)).await?;
    Ok(())
}

async fn timed<T, E: Into<SmtpError>>(
    timeout: Duration,
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, SmtpError> {
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result.map_err(Into::into),
        Err(_) => Err(SmtpError::Timeout(timeout)),
    }
}

/// lettre wants a peer address, which a Unix socket does not have. lettre
/// only hands it out, it does not use it itself.
#[derive(Debug)]
struct UnixSocket(UnixStream);

impl AsyncTokioStream for UnixSocket {
    fn peer_addr(&self) -> std::io::Result<SocketAddr> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Unix sockets have no socket address",
        ))
    }
}

impl AsyncRead for UnixSocket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for UnixSocket {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl fmt::Display for Connector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Connector::Tcp { host, port, .. } => write!(f, "{host}:{port}"),
            Connector::Unix(path) => write!(f, "{}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tcp(url: &str) -> (String, u16, Tls, Option<Credentials>, ClientId) {
        match Connector::from_url(url).unwrap() {
            Connector::Tcp {
                host,
                port,
                tls,
                credentials,
                hello_name,
            } => (host, port, tls, credentials, hello_name),
            Connector::Unix(_) => unreachable!(),
        }
    }

    #[test]
    fn urls_are_read_like_lettre_does() {
        let (host, port, tls, credentials, hello) = tcp("smtp://localhost");
        assert_eq!((host.as_str(), port), ("localhost", 25));
        assert!(matches!(tls, Tls::None));
        assert!(credentials.is_none());
        assert!(matches!(hello, ClientId::Domain(_)));

        let (_, port, tls, ..) = tcp("smtp://mail.example.org?tls=required");
        assert_eq!(port, 587);
        assert!(matches!(tls, Tls::Required(_)));
        let (_, port, tls, ..) = tcp("smtp://mail.example.org:2525?tls=opportunistic");
        assert_eq!(port, 2525);
        assert!(matches!(tls, Tls::Opportunistic(_)));
        let (_, port, tls, ..) = tcp("smtps://mail.example.org");
        assert_eq!(port, 465);
        assert!(matches!(tls, Tls::Wrapper(_)));

        let (_, _, _, credentials, hello) =
            tcp("smtp://us%40er:p%20w@127.0.0.1:2525/lists.example.org");
        assert_eq!(
            credentials,
            Some(Credentials::new("us@er".into(), "p w".into()))
        );
        assert_eq!(hello, ClientId::Domain("lists.example.org".into()));

        for invalid in [
            "localhost:25",
            "http://localhost",
            "smtp://localhost?tls=always",
        ] {
            assert!(Connector::from_url(invalid).is_err(), "{invalid}");
        }
    }
}
