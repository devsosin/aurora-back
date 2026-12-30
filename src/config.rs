use anyhow::{Context, Result};
use lettre::{transport::smtp::client::Certificate, Address};

/// Where the live frontend runs; always allowed.
pub const PRODUCTION_ORIGIN: &str = "https://aurora.sosin.biz";

/// TLS from the first byte. On every other port it starts with STARTTLS, which is then required.
const IMPLICIT_TLS_PORT: u16 = 465;
const DEFAULT_SENDER_NAME: &str = "오로라";
/// Gmail takes 500 in 24 hours. The count starts again at midnight, so two days can meet in them.
const DEFAULT_DAILY_LIMIT: i32 = 200;

#[derive(Clone)]
pub struct AppConfig {
    pub database_url: String,
    /// Origins, in addition to the production one, whose pages may change accounts and trips
    pub allowed_origins: Vec<String>,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        Ok(AppConfig {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL must be set")?,
            allowed_origins: parse_list(&std::env::var("ALLOWED_ORIGINS").unwrap_or_default()),
        })
    }

    pub fn allows_origin(&self, origin: &str) -> bool {
        origin == PRODUCTION_ORIGIN || self.allowed_origins.iter().any(|allowed| allowed == origin)
    }
}

/// No `Debug`: it holds the password.
#[derive(Clone)]
pub struct MailConfig {
    pub host: String,
    pub port: u16,
    pub implicit_tls: bool,
    pub user: String,
    pub password: String,
    pub from: Address,
    pub from_name: String,
    /// All mails of one day together
    pub daily_limit: i32,
    /// Trusted in addition to those of the system; only for the tests
    pub extra_root: Option<Certificate>,
}

impl MailConfig {
    /// `None` if mail is not set up.
    pub fn from_env() -> Result<Option<Self>> {
        Self::read(|name| std::env::var(name).ok())
    }

    fn read(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>> {
        let var = |name| {
            let value = var(name)?.trim().to_owned();
            Some(value).filter(|value| !value.is_empty())
        };
        let (host, user, password) = (var("SMTP_HOST"), var("SMTP_USER"), var("SMTP_PASSWORD"));
        if host.is_none() && user.is_none() && password.is_none() {
            return Ok(None);
        }
        let host = host.context("SMTP_HOST is missing")?;
        let user = user.context("SMTP_USER is missing")?;
        let port = match var("SMTP_PORT") {
            Some(port) => port.parse().context("SMTP_PORT is no port")?,
            None => IMPLICIT_TLS_PORT,
        };
        let daily_limit = match var("MAIL_DAILY_LIMIT") {
            Some(limit) => limit
                .parse()
                .ok()
                .filter(|limit| *limit > 0)
                .context("MAIL_DAILY_LIMIT is no number above 0")?,
            None => DEFAULT_DAILY_LIMIT,
        };
        Ok(Some(MailConfig {
            host,
            port,
            implicit_tls: port == IMPLICIT_TLS_PORT,
            from: var("MAIL_FROM_ADDRESS")
                .unwrap_or_else(|| user.clone())
                .parse()
                .context("the sender is no e-mail address: set MAIL_FROM_ADDRESS")?,
            from_name: var("MAIL_FROM_NAME").unwrap_or_else(|| DEFAULT_SENDER_NAME.to_owned()),
            user,
            password: password.context("SMTP_PASSWORD is missing")?,
            daily_limit,
            extra_root: None,
        }))
    }
}

fn parse_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_the_production_origin_and_listed_ones_only() {
        let config = AppConfig {
            database_url: String::new(),
            allowed_origins: parse_list(" http://localhost:5173, ,"),
        };
        for allowed in [PRODUCTION_ORIGIN, "http://localhost:5173"] {
            assert!(config.allows_origin(allowed), "{allowed}");
        }
        for other in [
            "",
            "null",
            "http://aurora.sosin.biz",
            "https://other.sosin.biz",
            "https://aurora.sosin.biz.example.com",
            "https://aurora.sosin.biz:8443",
            "http://localhost:5174",
        ] {
            assert!(!config.allows_origin(other), "{other}");
        }
    }

    fn mail(vars: &[(&str, &str)]) -> Result<Option<MailConfig>> {
        MailConfig::read(|name| {
            let (_, value) = vars.iter().find(|(key, _)| *key == name)?;
            Some((*value).to_owned())
        })
    }

    const LOGIN: [(&str, &str); 3] = [
        ("SMTP_HOST", "smtp.example.com"),
        ("SMTP_USER", "login@example.com"),
        ("SMTP_PASSWORD", "secret"),
    ];

    #[test]
    fn mail_needs_only_host_user_and_password() {
        let config = mail(&LOGIN).unwrap().unwrap();
        assert_eq!((config.port, config.implicit_tls), (465, true));
        assert_eq!(config.from.to_string(), "login@example.com");
        assert_eq!(config.from_name, "오로라");
        assert_eq!(config.daily_limit, 200);

        let more = [
            ("SMTP_PORT", "587"),
            ("MAIL_FROM_ADDRESS", "alias@example.com"),
            ("MAIL_FROM_NAME", "Other"),
            ("MAIL_DAILY_LIMIT", "50"),
        ];
        let config = mail(&[&LOGIN[..], &more].concat()).unwrap().unwrap();
        assert_eq!((config.port, config.implicit_tls), (587, false));
        assert_eq!(config.from.to_string(), "alias@example.com");
        assert_eq!(config.user, "login@example.com");
        assert_eq!((&*config.from_name, config.daily_limit), ("Other", 50));
    }

    #[test]
    fn mail_is_off_without_settings_and_refused_with_wrong_ones() {
        assert!(mail(&[]).unwrap().is_none());
        assert!(mail(&[("SMTP_HOST", " "), ("SMTP_USER", "")])
            .unwrap()
            .is_none());
        assert!(mail(&LOGIN[..2]).is_err());
        for wrong in [
            ("SMTP_PORT", "smtp"),
            ("MAIL_DAILY_LIMIT", "0"),
            ("MAIL_FROM_ADDRESS", "오로라"),
        ] {
            assert!(mail(&[&LOGIN[..], &[wrong]].concat()).is_err(), "{wrong:?}");
        }
    }
}
