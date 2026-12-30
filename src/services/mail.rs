//! Sends mail through the SMTP server of the settings, always over TLS.

use std::time::{Duration, Instant};

use anyhow::Context;
use axum::http::StatusCode;
use lettre::{
    address::AddressError,
    message::{header, Mailbox, MultiPart},
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
        Error as SmtpError,
    },
    Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use sqlx::PgPool;
use thiserror::Error;
use tokio::{
    sync::{Mutex, Semaphore},
    time::timeout,
};

use crate::{config::MailConfig, error::AppError, services::letter::Letter};

/// One retry. A request can wait for both.
const ATTEMPTS: usize = 2;
const ATTEMPT_TIME: Duration = Duration::from_secs(6);
/// At the same time
const MAX_CONNECTIONS: usize = 4;
/// A login to the server that only checks it answers for this long. Requests for unknown addresses
/// reach it too, and must not make one login each.
const CHECK_KEPT: Duration = Duration::from_secs(60);

pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    daily_limit: i32,
    connections: Semaphore,
    /// The last check and whether it worked
    checked: Mutex<Option<(Instant, bool)>>,
}

/// Holds no address: answers of a mail server can quote it.
#[derive(Debug, Error)]
pub enum MailError {
    #[error("the daily limit of mails is reached")]
    DailyLimit,
    #[error("the address cannot be used")]
    BadAddress(#[from] AddressError),
    #[error("the mail server answered {0}")]
    Answer(u16),
    #[error("no answer in time")]
    Timeout,
    #[error("no TLS connection")]
    Tls,
    #[error("no connection")]
    Connection,
    #[error("mail count failed")]
    Database(#[from] sqlx::Error),
}

impl MailError {
    fn can_retry(&self) -> bool {
        match self {
            MailError::Answer(code) => (400..500).contains(code),
            MailError::Timeout | MailError::Connection => true,
            _ => false,
        }
    }
}

impl From<SmtpError> for MailError {
    fn from(e: SmtpError) -> Self {
        if let Some(code) = e.status() {
            MailError::Answer(code.into())
        } else if e.is_timeout() {
            MailError::Timeout
        } else if e.is_tls() {
            MailError::Tls
        } else {
            MailError::Connection
        }
    }
}

impl From<MailError> for AppError {
    fn from(e: MailError) -> Self {
        let (code, message) = match e {
            MailError::Database(e) => return e.into(),
            MailError::DailyLimit => (
                "MAIL_LIMIT",
                "오늘은 메일을 더 보낼 수 없어요. 내일 다시 시도해 주세요.",
            ),
            _ => (
                "MAIL_FAILED",
                "메일을 보내지 못했어요. 잠시 뒤에 다시 시도해 주세요.",
            ),
        };
        AppError::Refused {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
            message,
        }
    }
}

impl Mailer {
    pub fn new(config: &MailConfig) -> anyhow::Result<Self> {
        let mut tls = TlsParameters::builder(config.host.clone());
        if let Some(root) = &config.extra_root {
            tls = tls.add_root_certificate(root.clone());
        }
        let tls = tls.build().context("TLS settings failed")?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
            .port(config.port)
            .tls(if config.implicit_tls {
                Tls::Wrapper(tls)
            } else {
                Tls::Required(tls)
            })
            .credentials(Credentials::new(
                config.user.clone(),
                config.password.clone(),
            ))
            .timeout(Some(ATTEMPT_TIME))
            .build();
        Ok(Mailer {
            transport,
            from: Mailbox::new(Some(config.from_name.clone()), config.from.clone()),
            daily_limit: config.daily_limit,
            connections: Semaphore::new(MAX_CONNECTIONS),
            checked: Mutex::default(),
        })
    }

    /// Tries it once more if that can help. A failure is logged.
    pub async fn send(&self, db: &PgPool, to: &str, letter: &Letter) -> Result<(), MailError> {
        let sent = self.send_counted(db, to, letter).await;
        if let Err(e) = &sent {
            tracing::error!("mail \"{}\" was not sent: {e}", letter.subject);
        }
        sent
    }

    async fn send_counted(&self, db: &PgPool, to: &str, letter: &Letter) -> Result<(), MailError> {
        let message = self.message(to.parse()?, letter);
        for attempt in 1.. {
            // Also a retry: the first one may have arrived without an answer.
            self.count(db).await?;
            let sent = self
                .in_time(async { self.transport.send(message.clone()).await.map(|_| ()) })
                .await;
            match sent {
                Err(e) if attempt < ATTEMPTS && e.can_retry() => {}
                done => return done,
            }
        }
        unreachable!("the last attempt returns")
    }

    /// Whether a mail could be sent now: logs in to the server without sending one. It does not wait
    /// for mails that are being sent, so its time does not tell that one is.
    pub async fn check(&self, db: &PgPool) -> Result<(), MailError> {
        let sent: Option<i32> =
            sqlx::query_scalar("SELECT sent FROM tb_mail_day WHERE day = CURRENT_DATE")
                .fetch_optional(db)
                .await?;
        if sent.unwrap_or(0) >= self.daily_limit {
            tracing::error!("the mail server cannot be used: {}", MailError::DailyLimit);
            return Err(MailError::DailyLimit);
        }
        // Held while logging in: the others wait for this answer.
        let mut last = self.checked.lock().await;
        if let Some((at, works)) = *last {
            if at.elapsed() < CHECK_KEPT {
                return works.then_some(()).ok_or(MailError::Connection);
            }
        }
        let done = self.log_in().await;
        if let Err(e) = &done {
            tracing::error!("the mail server cannot be used: {e}");
        }
        *last = Some((Instant::now(), done.is_ok()));
        done
    }

    async fn log_in(&self) -> Result<(), MailError> {
        for attempt in 1.. {
            let connected = match timeout(ATTEMPT_TIME, self.transport.test_connection()).await {
                Ok(Ok(true)) => Ok(()),
                Ok(Ok(false)) => Err(MailError::Connection),
                Ok(Err(e)) => Err(e.into()),
                Err(_) => Err(MailError::Timeout),
            };
            match connected {
                Err(e) if attempt < ATTEMPTS && e.can_retry() => {}
                done => return done,
            }
        }
        unreachable!("the last attempt returns")
    }

    /// For the operator: one attempt, not counted, with the whole error.
    pub async fn send_test(&self, to: &str) -> anyhow::Result<()> {
        let to = to.parse().context("this is no e-mail address")?;
        let message = self.message(to, &Letter::test());
        timeout(ATTEMPT_TIME * 2, self.transport.send(message))
            .await
            .context("no answer in time")?
            .context("the mail was not sent")?;
        Ok(())
    }

    /// Counts a mail of today, before it is sent.
    async fn count(&self, db: &PgPool) -> Result<(), MailError> {
        let counted = sqlx::query(
            "INSERT INTO tb_mail_day AS d (day, sent) VALUES (CURRENT_DATE, 1)
             ON CONFLICT (day) DO UPDATE SET sent = d.sent + 1 WHERE d.sent < $1",
        )
        .bind(self.daily_limit)
        .execute(db)
        .await?
        .rows_affected();
        if counted == 0 {
            return Err(MailError::DailyLimit);
        }
        Ok(())
    }

    async fn in_time<T>(
        &self,
        work: impl std::future::Future<Output = Result<T, SmtpError>>,
    ) -> Result<T, MailError> {
        let limited = async {
            let _connection = self.connections.acquire().await;
            work.await
        };
        match timeout(ATTEMPT_TIME, limited).await {
            Ok(done) => done.map_err(Into::into),
            Err(_) => Err(MailError::Timeout),
        }
    }

    fn message(&self, to: Address, letter: &Letter) -> Message {
        let domain = self.from.email.domain();
        Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(letter.subject)
            .message_id(Some(format!("<{:032x}@{domain}>", rand::random::<u128>())))
            // No automatic answers, please.
            .raw_header(header::HeaderValue::new(
                header::HeaderName::new_from_ascii_str("Auto-Submitted"),
                "auto-generated".to_owned(),
            ))
            .multipart(MultiPart::alternative_plain_html(
                letter.text(),
                letter.html(),
            ))
            .expect("sender and receiver are set")
    }
}
