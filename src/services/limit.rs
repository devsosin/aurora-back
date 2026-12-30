//! Limits on logins. The attempts are kept in memory: a restart forgets them.

use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    error::{AppError, AppResult},
    services::password::Hashing,
};

const WINDOW: Duration = Duration::from_secs(15 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Wrong passwords for one account
const ACCOUNT_ATTEMPTS: u32 = 10;
/// Requests with a password from one IP. Phones of one carrier can share an IP.
const CLIENT_ATTEMPTS: u32 = 30;
/// Mails with a code to one mailbox in a day, separately for sign-ups and new passwords
const MAILBOX_MAILS: u32 = 5;
/// Mails with a code that one IP asks for in a day
const CLIENT_MAILS: u32 = 20;
/// Consents of one account in a day
const CONSENTS: u32 = 5;
/// Keys per limit. A full map of them takes about 600 KB.
const MAX_KEYS: usize = 10_000;

pub struct LoginLimits {
    accounts: Limit,
    clients: Limit,
    mailboxes: Limit,
    mail_clients: Limit,
    consents: Limit,
    pub hashing: Hashing,
}

impl LoginLimits {
    /// Counts a request of this IP.
    pub fn client(&self, client: &str) -> AppResult<()> {
        self.clients.count(client, Instant::now())
    }

    /// Counts an attempt before its password is checked, so that parallel ones cannot pass together.
    pub fn account(&self, account: &str) -> AppResult<()> {
        self.accounts.count(account, Instant::now())
    }

    /// The password was right.
    pub fn forget_account(&self, account: &str) {
        self.accounts.forget(account);
    }

    /// Counts a mail that this IP asks for. `purpose` separates sign-ups and new passwords, so that
    /// one cannot block the other.
    pub fn mail(&self, client: &str, purpose: &str, email: &str) -> AppResult<()> {
        self.mail_clients.count(client, Instant::now())?;
        let mailbox = format!("{purpose} {}", mailbox(email));
        self.mailboxes.count(&mailbox, Instant::now())
    }

    pub fn consent(&self, account: &str) -> AppResult<()> {
        self.consents.count(account, Instant::now())
    }
}

impl Default for LoginLimits {
    fn default() -> Self {
        LoginLimits {
            accounts: Limit::new(ACCOUNT_ATTEMPTS, WINDOW, MAX_KEYS),
            clients: Limit::new(CLIENT_ATTEMPTS, WINDOW, MAX_KEYS),
            mailboxes: Limit::new(MAILBOX_MAILS, DAY, MAX_KEYS),
            mail_clients: Limit::new(CLIENT_MAILS, DAY, MAX_KEYS),
            consents: Limit::new(CONSENTS, DAY, MAX_KEYS),
            hashing: Hashing::default(),
        }
    }
}

struct Attempts {
    since: Instant,
    count: u32,
}

struct Limit {
    max: u32,
    window: Duration,
    max_keys: usize,
    hasher: RandomState,
    /// By the hash of the key, so that no address stays in memory and every entry is small
    attempts: Mutex<HashMap<u64, Attempts>>,
}

impl Limit {
    fn new(max: u32, window: Duration, max_keys: usize) -> Self {
        Limit {
            max,
            window,
            max_keys,
            hasher: RandomState::new(),
            attempts: Mutex::default(),
        }
    }

    fn count(&self, key: &str, now: Instant) -> AppResult<()> {
        let key = self.hasher.hash_one(key);
        let mut all = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        let is_over = |a: &Attempts| now.duration_since(a.since) >= self.window;

        if all.len() >= self.max_keys && !all.contains_key(&key) {
            all.retain(|_, a| !is_over(a));
            if all.len() >= self.max_keys {
                // The one that is furthest from its limit, so that flooding frees no blocked key.
                let least = all.iter().min_by_key(|(_, a)| (a.count, a.since));
                if let Some(least) = least.map(|(key, _)| *key) {
                    all.remove(&least);
                }
            }
        }

        let attempts = all.entry(key).or_insert(Attempts {
            since: now,
            count: 0,
        });
        if is_over(attempts) {
            *attempts = Attempts {
                since: now,
                count: 0,
            };
        }
        if attempts.count >= self.max {
            let wait = self.window - now.duration_since(attempts.since);
            return Err(AppError::TooManyAttempts {
                wait_secs: wait.as_secs() + 1,
            });
        }
        attempts.count += 1;
        Ok(())
    }

    fn forget(&self, key: &str) {
        let key = self.hasher.hash_one(key);
        self.attempts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key);
    }
}

/// Many spellings can reach one mailbox: everything after a `+`, and the dots of Gmail.
fn mailbox(email: &str) -> String {
    let (name, domain) = email.rsplit_once('@').unwrap_or((email, ""));
    let name = name.split('+').next().unwrap_or(name);
    if matches!(domain, "gmail.com" | "googlemail.com") {
        return format!("{}@gmail.com", name.replace('.', ""));
    }
    format!("{name}@{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_of_one_mailbox_count_together() {
        assert_eq!(mailbox("a.b+1@googlemail.com"), "ab@gmail.com");
        assert_eq!(mailbox("a.b+1@example.com"), "a.b@example.com");
        assert_eq!(mailbox("no address"), "no address@");
    }

    fn wait(result: AppResult<()>) -> Option<u64> {
        match result {
            Ok(()) => None,
            Err(AppError::TooManyAttempts { wait_secs }) => Some(wait_secs),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn blocks_one_key_until_its_window_ends() {
        let limit = Limit::new(2, WINDOW, 10);
        let start = Instant::now();
        let later = start + Duration::from_secs(60);
        assert_eq!(wait(limit.count("a", start)), None);
        assert_eq!(wait(limit.count("a", later)), None);
        assert_eq!(wait(limit.count("a", later)), Some(14 * 60 + 1));
        assert_eq!(wait(limit.count("b", later)), None);
        assert_eq!(wait(limit.count("a", start + WINDOW)), None);
    }

    #[test]
    fn a_right_password_starts_again() {
        let limit = Limit::new(1, WINDOW, 10);
        let now = Instant::now();
        assert_eq!(wait(limit.count("a", now)), None);
        limit.forget("a");
        assert_eq!(wait(limit.count("a", now)), None);
        assert!(wait(limit.count("a", now)).is_some());
    }

    #[test]
    fn stays_small_and_keeps_blocked_keys() {
        let limit = Limit::new(2, WINDOW, 100);
        let now = Instant::now();
        for _ in 0..2 {
            limit.count("blocked", now).unwrap();
        }
        for i in 0..1000 {
            limit.count(&format!("other {i}"), now).unwrap();
        }
        assert_eq!(limit.attempts.lock().unwrap().len(), 100);
        assert!(wait(limit.count("blocked", now)).is_some());

        limit.count("after the window", now + WINDOW).unwrap();
        assert_eq!(limit.attempts.lock().unwrap().len(), 1);
    }
}
