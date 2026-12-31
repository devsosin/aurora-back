//! The mails that people get, as plain text and as simple HTML.

use chrono::{DateTime, FixedOffset, Utc};

use crate::config::PRODUCTION_ORIGIN;

pub const CONTACT: &str = "sosincomp@gmail.com";

/// Everything in it is our own text: nothing that a person typed.
pub struct Letter {
    pub subject: &'static str,
    parts: Vec<Part>,
}

enum Part {
    Text(String),
    Code(String),
    Link { label: &'static str, url: String },
}

impl Letter {
    pub fn signup_code(code: &str) -> Self {
        Letter {
            subject: "[오로라] 가입 확인 코드",
            parts: vec![
                text("오로라 가입 화면에 아래 코드를 입력해 주세요."),
                Part::Code(code.to_owned()),
                text("코드는 10분 동안 쓸 수 있어요. 다른 사람에게 알려 주지 마세요."),
                text("가입을 신청하지 않았다면 이 메일은 지우셔도 돼요. 코드를 입력하지 않으면 계정이 만들어지지 않아요."),
            ],
        }
    }

    pub fn password_code(code: &str) -> Self {
        Letter {
            subject: "[오로라] 비밀번호 재설정 코드",
            parts: vec![
                text("오로라의 비밀번호 재설정 화면에 아래 코드를 입력해 주세요."),
                Part::Code(code.to_owned()),
                text("코드는 10분 동안 쓸 수 있어요. 다른 사람에게 알려 주지 마세요."),
                text("비밀번호 재설정을 신청하지 않았다면 이 메일은 지우셔도 돼요. 비밀번호는 바뀌지 않아요."),
            ],
        }
    }

    pub fn account_exists() -> Self {
        Letter {
            subject: "[오로라] 이미 가입한 이메일이에요",
            parts: vec![
                text("이 이메일로 만든 오로라 계정이 이미 있어요. 새로 가입할 필요 없이 로그인하시면 돼요."),
                text("비밀번호가 기억나지 않으면 로그인 화면에서 비밀번호를 다시 설정해 주세요."),
                text("가입을 신청하지 않았다면 이 메일은 지우셔도 돼요. 계정은 그대로예요."),
            ],
        }
    }

    pub fn welcome() -> Self {
        Letter {
            subject: "[오로라] 가입이 완료됐어요",
            parts: vec![text(
                "오로라 가입이 완료됐어요. 이제 어느 기기에서나 로그인해서 내 일정을 볼 수 있어요.",
            )],
        }
    }

    /// With the result of the consent that was given with the sign-up
    pub fn welcome_with_consent(decided_at: DateTime<Utc>, withdraw_token: &str) -> Self {
        let mut letter = Letter::welcome();
        letter
            .parts
            .extend(consent_result(true, decided_at, withdraw_token));
        letter
    }

    /// What article 50 (7) of the Network Act asks for: sender, decision, date and result, and
    /// nothing that advertises.
    pub fn consent(agreed: bool, decided_at: DateTime<Utc>, withdraw_token: &str) -> Self {
        Letter {
            subject: if agreed {
                "[오로라] 광고성 정보 수신 동의 처리 결과"
            } else {
                "[오로라] 광고성 정보 수신 동의 철회 처리 결과"
            },
            parts: consent_result(agreed, decided_at, withdraw_token),
        }
    }

    pub fn test() -> Self {
        Letter {
            subject: "[오로라] 시험 메일",
            parts: vec![text(
                "메일 설정을 확인하려고 보낸 메일이에요. 이 메일이 보이면 제대로 설정된 거예요.",
            )],
        }
    }

    pub fn text(&self) -> String {
        let mut all = String::new();
        for part in &self.parts {
            all += &match part {
                Part::Text(text) => format!("{text}\n\n"),
                Part::Code(code) => format!("{code}\n\n"),
                Part::Link { label, url } => format!("{label}: {url}\n\n"),
            };
        }
        all + &format!("--\n오로라 {PRODUCTION_ORIGIN}\n문의: {CONTACT}\n")
    }

    pub fn html(&self) -> String {
        let mut body = String::new();
        for part in &self.parts {
            body += &match part {
                Part::Text(text) => format!("<p>{text}</p>\n"),
                Part::Code(code) => format!(
                    "<p style=\"font-size:28px;font-weight:bold;letter-spacing:4px\">{code}</p>\n"
                ),
                Part::Link { label, url } => format!("<p><a href=\"{url}\">{label}</a></p>\n"),
            };
        }
        format!(
            "<!doctype html>\n<html lang=\"ko\"><head><meta charset=\"utf-8\"></head>\n\
             <body style=\"font-family:sans-serif;font-size:16px;line-height:1.6;color:#222\">\n\
             {body}<p style=\"font-size:13px;color:#666\"><a href=\"{PRODUCTION_ORIGIN}\">오로라</a><br>\
             문의: <a href=\"mailto:{CONTACT}\">{CONTACT}</a></p>\n</body></html>\n"
        )
    }
}

/// Without a login. A later campaign puts it into every mail.
pub fn withdraw_url(token: &str) -> String {
    format!("{PRODUCTION_ORIGIN}/v1/ad-consent/withdraw?token={token}")
}

/// The day in Korea
pub fn korean_date(at: DateTime<Utc>) -> String {
    let korea = FixedOffset::east_opt(9 * 60 * 60).expect("a valid offset");
    at.with_timezone(&korea)
        .format("%Y년 %-m월 %-d일")
        .to_string()
}

fn consent_result(agreed: bool, decided_at: DateTime<Utc>, withdraw_token: &str) -> Vec<Part> {
    let date = korean_date(decided_at);
    if agreed {
        vec![
            Part::Text(format!(
                "{date}에 오로라의 광고성 정보를 이메일로 받는 데 동의하셨고, 동의가 정상적으로 처리됐어요."
            )),
            text("동의는 언제든 철회할 수 있어요. 로그인하지 않아도 돼요."),
            Part::Link {
                label: "광고 메일 수신거부하기",
                url: withdraw_url(withdraw_token),
            },
        ]
    } else {
        vec![Part::Text(format!(
            "{date}에 오로라의 광고성 정보 수신 동의를 철회하셨고, 철회가 정상적으로 처리됐어요. 앞으로 광고 메일을 보내지 않아요."
        ))]
    }
}

fn text(text: &str) -> Part {
    Part::Text(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_those_of_korea() {
        let at = "2026-12-31T15:00:00Z".parse().unwrap();
        assert_eq!(korean_date(at), "2027년 1월 1일");
    }

    /// Mails that the clean-up does not know stay in the Sent folder for ever.
    #[test]
    fn the_gmail_clean_up_knows_every_subject() {
        let script = include_str!("../../scripts/gmail-cleanup.gs");
        let at = Utc::now();
        for letter in [
            Letter::signup_code("000000"),
            Letter::password_code("000000"),
            Letter::account_exists(),
            Letter::welcome(),
            Letter::welcome_with_consent(at, "t"),
            Letter::consent(true, at, "t"),
            Letter::consent(false, at, "t"),
            Letter::test(),
        ] {
            let subject = format!("'{}'", letter.subject);
            assert!(script.contains(&subject), "{subject}");
        }
    }

    #[test]
    fn a_consent_result_names_sender_decision_and_date() {
        let at = "2026-12-30T03:00:00Z".parse().unwrap();
        for (letter, decision, link) in [
            (Letter::consent(true, at, "t"), "동의하셨고", true),
            (Letter::welcome_with_consent(at, "t"), "동의하셨고", true),
            (Letter::consent(false, at, "t"), "철회하셨고", false),
        ] {
            for body in [letter.text(), letter.html()] {
                for part in [
                    "오로라의 광고성 정보",
                    "2026년 12월 30일",
                    decision,
                    "처리됐어요",
                ] {
                    assert!(body.contains(part), "{part}\n{body}");
                }
                assert_eq!(body.contains(&withdraw_url("t")), link);
                assert!(!body.contains("(광고)"));
            }
        }
    }
}
