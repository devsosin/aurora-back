//! How mail is sent, against a fake mail server on this machine.

mod common;

use std::{
    process::{Command, Output},
    time::{Duration, Instant},
};

use backend::{
    config::MailConfig,
    services::{letter::Letter, mail::Mailer},
};
use sqlx::PgPool;

use common::post::{Post, USER};

const TO: &str = "hidden@example.com";

fn mailer(config: &MailConfig) -> Mailer {
    Mailer::new(config).unwrap()
}

async fn sent_today(db: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT COALESCE(sum(sent), 0) FROM tb_mail_day")
        .fetch_one(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn a_mail_has_our_name_and_both_forms(db: PgPool) {
    for inbox in [Post::start().await, Post::start_with_tls().await] {
        let mut config = inbox.config();
        config.from = "alias@example.com".parse().unwrap();
        let letter = Letter::signup_code("012345");
        mailer(&config).send(&db, TO, &letter).await.unwrap();

        let received = inbox.received();
        assert_eq!(received.len(), 1);
        let mail = &received[0];
        assert_eq!(mail.to, TO);
        assert_eq!(mail.from, "<alias@example.com>");
        let (headers, _) = mail.raw.split_once("\r\n\r\n").unwrap();
        // RFC 2047: the Base64 of 오로라 in UTF-8
        let from = "From: =?utf-8?b?7Jik66Gc6528?= <alias@example.com>";
        for line in [
            from,
            "To: hidden@example.com",
            "Auto-Submitted: auto-generated",
        ] {
            assert!(headers.lines().any(|l| l == line), "{line}\n{headers}");
        }
        for start in [
            "Subject: ",
            "Date: ",
            "Message-ID: <",
            "MIME-Version: 1.0",
            "Content-Type: multipart/alternative",
        ] {
            let found = headers.lines().any(|l| l.starts_with(start));
            assert!(found, "{start}\n{headers}");
        }
        assert!(headers.is_ascii());
        let [text, html] = mail.bodies();
        for body in [&text, &html] {
            assert!(body.contains("012345") && body.contains("sosincomp@gmail.com"));
        }
        assert!(!text.contains('<') && html.contains("<html lang=\"ko\">"));
        assert_eq!(mail.code(), "012345");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_server_that_cannot_prove_itself_gets_nothing(db: PgPool) {
    let inbox = Post::start().await;
    let mut unknown_certificate = inbox.config();
    unknown_certificate.extra_root = None;
    let mut other_name = inbox.config();
    other_name.host = "127.0.0.1".to_owned();
    for config in [unknown_certificate, other_name] {
        let sent = mailer(&config).send(&db, TO, &Letter::welcome()).await;
        assert!(sent.is_err());
    }
    assert!(inbox.received().is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn only_a_passing_failure_is_tried_once_more(db: PgPool) {
    for (answers, tries, works) in [
        (&["451 later"][..], 2, true),
        (&["451 later", "451 later", "451 later"], 2, false),
        (&["550 no"], 1, false),
    ] {
        let before = sent_today(&db).await;
        let inbox = Post::start().await;
        inbox.refuse(answers);
        let sent = inbox.mailer().send(&db, TO, &Letter::welcome()).await;
        assert_eq!(sent.is_ok(), works, "{answers:?}");
        assert_eq!(inbox.connections(), tries, "{answers:?}");
        // Google may have counted a mail that failed here, so every try counts.
        assert_eq!(sent_today(&db).await - before, tries as i64);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_silent_server_does_not_hold_a_request(db: PgPool) {
    let inbox = Post::start().await;
    inbox.be_silent(true);
    let start = Instant::now();
    assert!(inbox.mailer().check(&db).await.is_err());
    let time = start.elapsed();
    assert!(time < Duration::from_secs(14), "{time:?}");
    assert_eq!(inbox.connections(), 2);
}

/// Requests for unknown addresses make no login each, and the time of a check does not tell
/// whether a mail is being sent.
#[sqlx::test(migrations = "./migrations")]
async fn a_check_is_shared_and_waits_for_no_mail(db: PgPool) {
    let inbox = Post::start().await;
    let mailer = inbox.mailer();
    inbox.be_silent(true);
    let sends: Vec<_> = (0..4)
        .map(|_| {
            let (mailer, db) = (mailer.clone(), db.clone());
            tokio::spawn(async move { mailer.send(&db, TO, &Letter::welcome()).await })
        })
        .collect();
    while inbox.connections() < 4 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Until they wait for the answer to their login
    tokio::time::sleep(Duration::from_millis(500)).await;
    inbox.be_silent(false);
    let start = Instant::now();
    for _ in 0..3 {
        mailer.check(&db).await.unwrap();
    }
    let time = start.elapsed();
    assert!(time < Duration::from_secs(3), "{time:?}");
    assert_eq!(inbox.connections(), 5);
    sends.iter().for_each(|send| send.abort());
}

#[sqlx::test(migrations = "./migrations")]
async fn all_mails_of_a_day_have_a_limit(db: PgPool) {
    let inbox = Post::start().await;
    let mut config = inbox.config();
    config.daily_limit = 2;
    let mailer = mailer(&config);
    for works in [true, true, false] {
        assert_eq!(mailer.check(&db).await.is_ok(), works);
        let sent = mailer.send(&db, TO, &Letter::welcome()).await;
        assert_eq!(sent.is_ok(), works);
    }
    assert_eq!(inbox.received().len(), 2);
    sqlx::query("UPDATE tb_mail_day SET day = day - 1")
        .execute(&db)
        .await
        .unwrap();
    assert!(mailer.send(&db, TO, &Letter::welcome()).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_operator_sends_a_test_mail() {
    let inbox = Post::start().await;
    let config = inbox.config();
    let name = format!("aurora-test-{:x}.pem", rand::random::<u64>());
    let roots = std::env::temp_dir().join(name);
    std::fs::write(&roots, &inbox.certificate).unwrap();
    let port = config.port.to_string();
    let run = |args: &[&str], user: &str| -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_backend"));
        Command::env_clear(&mut command);
        let settings = [
            ("SSL_CERT_FILE", roots.to_str().unwrap()),
            ("SMTP_HOST", &config.host),
            ("SMTP_PORT", &port),
            ("SMTP_USER", user),
            ("SMTP_PASSWORD", &config.password),
        ];
        Command::envs(&mut command, settings);
        // Away from the repository, so that no local settings file is read.
        command.current_dir(std::env::temp_dir()).args(args);
        command.output().unwrap()
    };
    let works = run(&["send-test-mail", TO], USER);
    let refused = [
        run(&["send-test-mail", TO], ""),
        run(&["send-test-mail", "nobody"], USER),
        run(&["send-test-mail"], USER),
        // Gone: people set a new password themselves.
        run(&["reset-password", TO], USER),
    ];
    std::fs::remove_file(&roots).unwrap();
    assert!(works.status.success(), "{works:?}");
    for output in refused {
        assert!(!output.status.success(), "{output:?}");
    }
    let received = inbox.received();
    assert_eq!((received.len(), &*received[0].to), (1, TO));
}
