//! Nói chuyện với máy chủ của Zalo Bot và Telegram Bot. Hai bên nhận lệnh giống nhau: `<gốc>/bot<mã>/<lệnh>`, dữ liệu JSON.

use super::text::cut;
use super::{Contact, Failure, Service, Token};
use crate::{tr, trf};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use ureq::Error;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Tin dài nhất mà cả hai bên đều nhận. Zalo cho 2000 ký tự, Telegram cho 4096.
pub const LONGEST: usize = 2000;

/// Đợi máy chủ làm xong một lệnh lâu nhất chừng này.
const PATIENCE: Duration = Duration::from_secs(20);
/// Mỗi lần hỏi có ai nhắn cho bot không thì máy chủ giữ máy chừng này giây.
const LISTEN_SECONDS: u64 = 5;
/// Máy chủ bắt đợi lâu hơn chừng này thì cứ thử lại sớm hơn.
const LONGEST_WAIT: Duration = Duration::from_secs(24 * 3600);
/// Hết hạn mức tin của tháng thì lâu lâu mới thử lại.
const QUOTA_WAIT: Duration = Duration::from_secs(3600);

pub struct Client {
    agent: ureq::Agent,
    /// Địa chỉ gốc của Zalo và Telegram.
    roots: [String; 2],
}

impl Default for Client {
    fn default() -> Self {
        Self::new(["https://bot-api.zaloplatforms.com", "https://api.telegram.org"].map(String::from))
    }
}

impl Client {
    pub fn new(roots: [String; 2]) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            // Tin những chứng chỉ mà hệ điều hành tin.
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(crypto()))
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            // Mã của bot nằm trong địa chỉ, nên không đi theo khi bị chuyển sang nơi khác.
            .max_redirects(0)
            .build();
        Self { agent: config.into(), roots }
    }

    /// Tên của bot có mã này.
    pub fn bot_name(&self, service: Service, token: &Token) -> Result<String, Failure> {
        let bot = self.call(service, token, "getMe", &json!({}), PATIENCE)?;
        let name = match service {
            Service::Zalo => &bot["account_name"],
            Service::Telegram => &bot["username"],
        };
        plain(name).ok_or_else(|| strange(service))
    }

    pub fn send(&self, service: Service, token: &Token, chat: &str, text: &str) -> Result<(), Failure> {
        let mut message = json!({ "chat_id": chat, "text": text });
        if service == Service::Telegram {
            // Tên máy như `github.com` thì Telegram coi là đường dẫn và đính kèm hình của trang đó.
            message["link_preview_options"] = json!({ "is_disabled": true });
        }
        self.call(service, token, "sendMessage", &message, PATIENCE).map(drop)
    }

    /// Đợi vài giây xem ai vừa nhắn cho bot. `next` là số của tin kế tiếp cần đọc, chỉ Telegram dùng.
    pub fn listen(&self, service: Service, token: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure> {
        let question = match service {
            Service::Zalo => json!({ "timeout": LISTEN_SECONDS.to_string() }),
            Service::Telegram => json!({ "timeout": LISTEN_SECONDS, "offset": *next }),
        };
        let mut news = self.call(service, token, "getUpdates", &question, PATIENCE)?;
        let updates = match news.take() {
            Value::Array(updates) => updates,
            // Zalo đưa mỗi lần một tin, không gói trong danh sách.
            single => vec![single],
        };
        let latest = updates.iter().filter_map(|update| update["update_id"].as_i64()).max();
        *next = latest.map_or(*next, |latest| latest + 1);
        Ok(updates.iter().filter_map(sender).collect())
    }

    fn call(&self, service: Service, token: &Token, method: &str, body: &Value, patience: Duration) -> Result<Value, Failure> {
        let url = format!("{}/bot{}/{method}", self.roots[service as usize], token.0);
        let request = self.agent.post(&url).config().timeout_global(Some(patience)).build();
        let mut reply = request.send_json(body).map_err(|error| unreachable(service, &error))?;
        let mut answer: Value = match reply.body_mut().read_json() {
            Ok(answer) => answer,
            Err(error @ (Error::Timeout(_) | Error::Io(_))) => return Err(unreachable(service, &error)),
            // Chỗ này có thể là trang đăng nhập của Wi-Fi công cộng, nên lát nữa thử lại.
            Err(_) => return Err(strange(service)),
        };
        if answer["ok"] == true {
            return Ok(answer["result"].take());
        }
        let code = answer["error_code"].as_i64().unwrap_or_else(|| reply.status().as_u16().into());
        let words = answer["description"].as_str().unwrap_or_default().replace(&token.0, "…");
        let after = answer["parameters"]["retry_after"].as_u64().map(|wait| Duration::from_secs(wait).min(LONGEST_WAIT));
        // Hỏi có ai nhắn không mà hết giờ thì chỉ là chưa có ai nhắn.
        if method == "getUpdates" && code == 408 { Ok(Value::Null) } else { Err(refusal(service, code, &words, after)) }
    }
}

/// Bộ mã hoá viết bằng C và hợp ngữ có sẵn, dựng được cho Windows mà không cần thêm công cụ.
#[expect(deprecated, reason = "chỉ là lời nhắc rằng bộ này chưa có thuật toán chống máy tính lượng tử")]
fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Một dòng chữ không rỗng, để hiện lên màn hình.
fn plain(value: &Value) -> Option<String> {
    let words: Vec<&str> = value.as_str()?.split_whitespace().collect();
    Some(cut(&words.join(" "), 60)).filter(|text| !text.is_empty())
}

/// Ai nhắn cho bot, hoặc nhóm nào vừa có bot.
fn sender(update: &Value) -> Option<Contact> {
    let message = ["message", "channel_post", "my_chat_member"].iter().map(|kind| &update[kind]).find(|part| part.is_object())?;
    let (from, chat) = (&message["from"], &message["chat"]);
    let is_gone = matches!(message["new_chat_member"]["status"].as_str(), Some("left" | "kicked"));
    if from["is_bot"] == true || is_gone {
        return None;
    }
    // Telegram dùng số, Zalo dùng chữ.
    let chat_id = chat["id"].as_str().map(str::to_owned).or_else(|| Some(chat["id"].as_i64()?.to_string()))?;
    let person = plain(&from["display_name"]).or_else(|| {
        let names: Vec<&str> = ["first_name", "last_name"].iter().filter_map(|part| from[part].as_str()).collect();
        plain(&names.join(" ").into())
    });
    let is_group = [&chat["type"], &chat["chat_type"]].iter().any(|kind| matches!(kind.as_str(), Some("group" | "supergroup" | "GROUP")));
    let name = match (plain(&chat["title"]), person) {
        (Some(title), _) => title,
        (None, Some(person)) if is_group => trf!("nhóm có {person}", "{person}'s group"),
        (None, Some(person)) => person,
        (None, None) => trf!("cuộc trò chuyện {chat_id}", "chat {chat_id}"),
    };
    Some(Contact { chat: chat_id, name })
}

/// Chưa nói chuyện được với máy chủ. Không đưa nguyên văn lỗi ra, vì trong đó có thể có địa chỉ chứa mã của bot.
fn unreachable(service: Service, error: &Error) -> Failure {
    let why = match error {
        Error::Timeout(_) => trf!("máy chủ của {service} không trả lời", "the {service} server is not responding"),
        Error::Tls(_) | Error::Rustls(_) => unsafe_server(service),
        Error::Io(error) if error.kind() == std::io::ErrorKind::InvalidData => unsafe_server(service),
        _ => trf!("không kết nối được tới máy chủ của {service}", "cannot connect to the {service} server"),
    };
    let hint = if service == Service::Telegram {
        tr!(". Nhiều nhà mạng ở Việt Nam chặn Telegram", ". Many providers in Vietnam block Telegram")
    } else {
        ""
    };
    Failure::Later { reason: why + hint, after: None }
}

fn unsafe_server(service: Service) -> String {
    trf!(
        "không xác minh được máy chủ của {service}, hãy xem ngày giờ của máy có đúng không",
        "cannot verify the {service} server, check that the date and time on this computer are right"
    )
}

fn strange(service: Service) -> Failure {
    Failure::Later {
        reason: trf!("máy chủ của {service} trả lời không hiểu được", "the {service} server gave an answer that could not be understood"),
        after: None,
    }
}

/// Máy chủ có trả lời nhưng không làm theo.
fn refusal(service: Service, code: i64, words: &str, after: Option<Duration>) -> Failure {
    let later = |reason: &str, after| Failure::Later { reason: reason.to_owned(), after };
    match (service, code) {
        (_, 401) | (Service::Telegram, 404) => {
            Failure::Stuck(tr!("mã của bot không đúng hoặc đã bị thay", "the bot token is wrong or has been replaced").into())
        }
        (Service::Zalo, 410 | 422) | (Service::Telegram, 403) => {
            Failure::Stuck(tr!("người nhận không cho bot này nhắn nữa", "the recipient no longer allows this bot to send messages").into())
        }
        // Nhóm được nâng cấp thì mang mã khác, nên phải chọn lại người nhận.
        (Service::Telegram, 400) if ["chat not found", "upgraded to a supergroup"].iter().any(|sign| words.contains(sign)) => {
            Failure::Stuck(tr!("bot không tìm thấy người nhận", "the bot cannot find the recipient").into())
        }
        (Service::Telegram, 409) => {
            Failure::Stuck(tr!("bot này đang được một chương trình khác dùng", "another program is using this bot").into())
        }
        (Service::Zalo, 429) => later(
            tr!("bot đã hết số tin Zalo cho gửi trong tháng", "the bot has used up its Zalo messages for this month"),
            Some(QUOTA_WAIT),
        ),
        (Service::Telegram, 429) => {
            later(tr!("Telegram bắt đợi vì có quá nhiều tin", "Telegram asks to wait because there are too many messages"), after)
        }
        (_, 400..=499) if code != 408 => {
            Failure::Refused(trf!("{service} từ chối ({code}: {})", "{service} refused ({code}: {})", cut(words, 100)))
        }
        _ => later(&trf!("máy chủ của {service} đang có lỗi ({code})", "the {service} server has a problem ({code})"), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{Receiver, channel};

    const SECRET: &str = "4839574812:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";

    fn token() -> Token {
        Token::find(SECRET).unwrap()
    }

    /// Một yêu cầu mà máy chủ giả nhận được.
    struct Asked {
        line: String,
        body: Value,
    }

    /// Máy chủ giả, đưa lần lượt các câu trả lời đã soạn (mã HTTP và nội dung).
    fn server(answers: Vec<(&str, String)>) -> (Client, Receiver<Asked>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let answers: Vec<(String, String)> = answers.into_iter().map(|(status, body)| (status.to_owned(), body)).collect();
        let (asked, requests) = channel();
        std::thread::spawn(move || {
            for (status, answer) in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    reader.read_line(&mut head).unwrap();
                }
                let size = head.lines().find_map(|line| line.to_lowercase().strip_prefix("content-length: ")?.parse().ok());
                let mut body = vec![0; size.unwrap_or(0)];
                reader.read_exact(&mut body).unwrap();
                let _ = asked.send(Asked { line: head.lines().next().unwrap().to_owned(), body: serde_json::from_slice(&body).unwrap() });
                let _ = write!(&stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            }
        });
        (Client::new([root.clone(), root]), requests)
    }

    /// Hỏi tên bot, và máy chủ trả lời thế này.
    fn ask(service: Service, status: &str, body: &str) -> Result<String, Failure> {
        server(vec![(status, body.to_owned())]).0.bot_name(service, &token())
    }

    fn fine(result: Value) -> (&'static str, String) {
        ("200 OK", json!({ "ok": true, "result": result }).to_string())
    }

    fn contact(chat: &str, name: &str) -> Contact {
        Contact { chat: chat.into(), name: name.into() }
    }

    #[test]
    fn both_services_are_spoken_to() {
        // Các câu trả lời chép từ tài liệu của Zalo và Telegram.
        let hello = json!({ "event_name": "message.text.received", "message": {
            "message_id": "2d758cb5e222177a4e35", "date": 1750316131602u64, "text": "Xin chào", "message_type": "CHAT_TEXT",
            "from": { "id": "6ede9afa66b88fe6d6a9", "display_name": "Ted", "is_bot": false },
            "chat": { "id": "6ede9afa66b88fe6d6a9", "chat_type": "PRIVATE" } } });
        let sent = json!({ "message_id": "82599fa32f56d00e8941", "date": 1749632637199u64 });
        let (client, asked) = server(vec![
            fine(
                json!({ "id": "1459232241454765289", "account_name": "bot.VDKyGxQvc", "account_type": "BASIC", "can_join_groups": false }),
            ),
            fine(hello),
            fine(sent),
        ]);
        let mut next = 0;
        assert_eq!(client.bot_name(Service::Zalo, &token()).unwrap(), "bot.VDKyGxQvc");
        assert_eq!(client.listen(Service::Zalo, &token(), &mut next).unwrap(), [contact("6ede9afa66b88fe6d6a9", "Ted")]);
        client.send(Service::Zalo, &token(), "6ede9afa66b88fe6d6a9", "🔴 a.vn: mất kết nối").unwrap();
        let asked: Vec<Asked> = asked.iter().collect();
        assert_eq!(asked[0].line, format!("POST /bot{SECRET}/getMe HTTP/1.1"));
        assert_eq!((asked[1].line.contains("/getUpdates "), &asked[1].body), (true, &json!({ "timeout": "5" })));
        let message = json!({ "chat_id": "6ede9afa66b88fe6d6a9", "text": "🔴 a.vn: mất kết nối" });
        assert_eq!((asked[2].line.contains("/sendMessage "), &asked[2].body), (true, &message));

        let private = json!({ "update_id": 870, "message": { "message_id": 5, "date": 1750316131, "text": "/start",
            "from": { "id": 77, "is_bot": false, "first_name": "Lan", "last_name": "Trần" },
            "chat": { "id": 77, "first_name": "Lan", "last_name": "Trần", "type": "private" } } });
        let group = json!({ "update_id": 871, "my_chat_member": { "date": 1750316132,
            "from": { "id": 77, "is_bot": false, "first_name": "Lan" }, "new_chat_member": { "status": "member" },
            "chat": { "id": -100200300, "title": "Trực mạng", "type": "supergroup" } } });
        let (client, asked) = server(vec![
            fine(json!({ "id": 4839574812u64, "is_bot": true, "first_name": "Báo mạng", "username": "baomang_bot" })),
            fine(json!([private, group])),
            fine(json!([])),
            fine(json!({ "message_id": 6 })),
        ]);
        assert_eq!(client.bot_name(Service::Telegram, &token()).unwrap(), "baomang_bot");
        let heard = client.listen(Service::Telegram, &token(), &mut next).unwrap();
        assert_eq!(heard, [contact("77", "Lan Trần"), contact("-100200300", "Trực mạng")]);
        assert_eq!(client.listen(Service::Telegram, &token(), &mut next).unwrap(), []);
        client.send(Service::Telegram, &token(), "-100200300", "tin").unwrap();
        let asked: Vec<Asked> = asked.iter().collect();
        assert_eq!(asked[1].body, json!({ "timeout": 5, "offset": 0 }));
        assert_eq!(asked[2].body, json!({ "timeout": 5, "offset": 872 }), "tin đã đọc thì không đọc lại");
        assert_eq!(asked[3].body, json!({ "chat_id": "-100200300", "text": "tin", "link_preview_options": { "is_disabled": true } }));
    }

    #[test]
    fn senders_are_named() {
        let heard = |message: Value| sender(&json!({ "message": message }));
        let zalo_group = json!({ "from": { "display_name": "Ted" }, "chat": { "id": "g1", "chat_type": "GROUP" } });
        assert_eq!(heard(zalo_group), Some(contact("g1", "nhóm có Ted")));
        assert_eq!(heard(json!({ "from": {}, "chat": { "id": 5 } })), Some(contact("5", "cuộc trò chuyện 5")));
        let long =
            heard(json!({ "from": { "display_name": format!("Tên\n\tdài {}", "x".repeat(99)) }, "chat": { "id": 5 } })).unwrap().name;
        assert!(long.starts_with("Tên dài xx") && long.chars().count() == 60, "{long}");
        assert_eq!(
            heard(json!({ "from": { "is_bot": true, "first_name": "Bot" }, "chat": { "id": 5 } })),
            None,
            "bot khác thì không phải người nhận"
        );
        assert_eq!(heard(json!({ "from": { "first_name": "Lan" } })), None);
        let left = json!({ "my_chat_member": { "from": {}, "new_chat_member": { "status": "kicked" }, "chat": { "id": 5 } } });
        assert_eq!(sender(&left), None, "bot vừa bị mời ra khỏi nhóm");
    }

    #[test]
    fn strange_answers_do_not_crash() {
        for service in [Service::Zalo, Service::Telegram] {
            for body in [
                "",
                "<html>Đăng nhập Wi-Fi</html>",
                "null",
                "[]",
                "7",
                "{\"ok\":true}",
                "{\"ok\":true,\"result\":[]}",
                "{\"ok\":true,\"result\":{\"username\":7}}",
            ] {
                let answer = ask(service, "200 OK", body);
                assert!(matches!(answer, Err(Failure::Later { .. })), "{service} {body:?}: {answer:?}");
                let (client, _asked) = server(vec![("200 OK", body.to_owned())]);
                let _ = client.listen(service, &token(), &mut 0);
            }
            let (client, _asked) =
                server(vec![fine(json!([null, 7, {}, { "message": [] }, { "update_id": "x", "message": { "chat": {} } }]))]);
            assert_eq!(client.listen(service, &token(), &mut 0).unwrap(), []);
        }
    }

    #[test]
    fn absurd_wait_is_shortened() {
        let body = json!({ "ok": false, "error_code": 429, "description": "", "parameters": { "retry_after": u64::MAX } });
        let Failure::Later { after: Some(after), .. } = ask(Service::Telegram, "200 OK", &body.to_string()).unwrap_err() else { panic!() };
        assert_eq!(after, LONGEST_WAIT, "cộng một số quá lớn vào giờ hiện tại thì chương trình ngừng gửi hẳn");
    }

    #[test]
    fn failures_are_explained() {
        let reply = |service, code: i64, words: &str| {
            let body = json!({ "ok": false, "error_code": code, "description": words, "parameters": { "retry_after": 17 } });
            ask(service, "200 OK", &body.to_string()).unwrap_err()
        };
        let stuck = |service, code, words| matches!(reply(service, code, words), Failure::Stuck(_));
        for service in [Service::Zalo, Service::Telegram] {
            assert_eq!(reply(service, 401, "Unauthorized"), Failure::Stuck("mã của bot không đúng hoặc đã bị thay".into()));
            assert!(
                matches!(reply(service, 500, ""), Failure::Later { after: None, .. })
                    && matches!(reply(service, 408, ""), Failure::Later { .. })
            );
        }
        assert!(
            stuck(Service::Zalo, 410, "")
                && stuck(Service::Zalo, 422, "")
                && stuck(Service::Telegram, 403, "Forbidden: bot was blocked by the user")
        );
        assert!(
            stuck(Service::Telegram, 400, "Bad Request: chat not found")
                && stuck(Service::Telegram, 400, "Bad Request: group chat was upgraded to a supergroup chat")
                && stuck(Service::Telegram, 404, "Not Found")
                && stuck(Service::Telegram, 409, "Conflict")
        );
        assert!(matches!(reply(Service::Zalo, 429, ""), Failure::Later { after: Some(QUOTA_WAIT), .. }));
        assert!(matches!(reply(Service::Telegram, 429, ""), Failure::Later { after: Some(wait), .. } if wait.as_secs() == 17));
        assert_eq!(reply(Service::Zalo, 423, "Nội dung bị cấm").reason(), "Zalo từ chối (423: Nội dung bị cấm)");
        assert!(matches!(reply(Service::Telegram, 400, "message is too long"), Failure::Refused(_)));
        let http_only = ask(Service::Telegram, "502 Bad Gateway", "{}").unwrap_err();
        assert_eq!(http_only.reason(), "máy chủ của Telegram đang có lỗi (502)");
    }

    #[test]
    fn silence_while_listening_is_no_failure() {
        let (client, _asked) =
            server(vec![("200 OK", json!({ "ok": false, "error_code": 408, "description": "Request timeout" }).to_string())]);
        assert_eq!(client.listen(Service::Zalo, &token(), &mut 0).unwrap(), []);
    }

    #[test]
    fn token_never_shows_up_in_words() {
        let leaky = json!({ "ok": false, "error_code": 400, "description": format!("bad path /bot{SECRET}/getMe") }).to_string();
        let refused = ask(Service::Zalo, "400 Bad Request", &leaky).unwrap_err();
        assert_eq!(refused.reason(), "Zalo từ chối (400: bad path /bot…/getMe)");
        let nowhere = Client::new(["http://127.0.0.1:1", "http://không hợp lệ"].map(String::from));
        for service in [Service::Zalo, Service::Telegram] {
            let failure = nowhere.bot_name(service, &token()).unwrap_err();
            assert!(!format!("{failure:?}").contains("AAHdq"), "{failure:?}");
        }
    }

    #[test]
    fn redirects_are_not_followed() {
        let (elsewhere, asked) = server(vec![fine(json!({ "account_name": "bot.gia" }))]);
        let there = format!("302 Found\r\nLocation: {}/bot{SECRET}/getMe", elsewhere.roots[0]);
        let answer = ask(Service::Zalo, &there, "{}");
        assert!(matches!(answer, Err(Failure::Later { .. })), "{answer:?}");
        assert!(asked.try_recv().is_err(), "mã của bot không được đi sang nơi khác");
    }

    #[test]
    fn lost_network_is_worth_another_try() {
        let nobody = Client::new(["http://127.0.0.1:1".to_owned(), "http://127.0.0.1:1".to_owned()]);
        let failure = nobody.bot_name(Service::Zalo, &token()).unwrap_err();
        assert_eq!(failure, Failure::Later { reason: "không kết nối được tới máy chủ của Zalo".into(), after: None });
        assert!(nobody.bot_name(Service::Telegram, &token()).unwrap_err().reason().ends_with("Nhiều nhà mạng ở Việt Nam chặn Telegram"));

        // Nhận kết nối rồi im lặng.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", silent.local_addr().unwrap());
        let client = Client::new([root.clone(), root]);
        let failure = client.call(Service::Zalo, &token(), "getMe", &json!({}), Duration::from_millis(200)).unwrap_err();
        assert_eq!(failure.reason(), "máy chủ của Zalo không trả lời");
    }

    #[test]
    #[ignore = "hỏi máy chủ thật của Zalo và Telegram bằng một mã bịa"]
    fn real_servers_know_a_wrong_token() {
        let client = Client::default();
        for service in [Service::Zalo, Service::Telegram] {
            assert_eq!(client.bot_name(service, &token()).unwrap_err(), Failure::Stuck("mã của bot không đúng hoặc đã bị thay".into()));
        }
    }
}
