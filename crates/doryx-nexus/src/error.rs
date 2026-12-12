//! Errors with one Russian message each. Messages never contain the API key: server texts
//! are passed through [`crate::secret::redact`] before they are stored here.

use std::fmt;

/// Premium-only direct downloads (the exact text the UI shows).
pub const PREMIUM_ONLY: &str = "Скачивание прямо из DXMod доступно только с Nexus Premium. \
     Откройте страницу мода и нажмите «Mod Manager Download» — DXMod поймает ссылку.";

/// An expired nxm link (the exact text the UI shows).
pub const LINK_EXPIRED: &str =
    "Ссылка устарела — нажмите Mod Manager Download на сайте ещё раз";

/// Whole minutes to wait (at least 1): `«Попробуйте снова через N мин.»`.
pub fn wait_minutes(secs: u64) -> u64 {
    secs.div_ceil(60).max(1)
}

/// `«Попробуйте снова через N мин.»`
pub fn try_again_in(secs: u64) -> String {
    format!("Попробуйте снова через {} мин.", wait_minutes(secs))
}

/// Why Nexus refused to change the endorsement of one mod: the error codes of its answer (the
/// ones Vortex names, `nexus_integration/util.ts`), plus «You must provide a version».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkRefusal {
    /// `NOT_DOWNLOADED_MOD`: this account never downloaded the mod.
    NotDownloaded,
    /// `TOO_SOON_AFTER_DOWNLOAD`: within 15 minutes of the download.
    TooSoon,
    /// `IS_OWN_MOD` / `IS_OWN_CONTENT`: the account's own mod.
    OwnMod,
    /// «You must provide a version»: the mod has no version.
    NoVersion,
}

impl MarkRefusal {
    /// The Russian text shown for the mod.
    pub fn text(self) -> &'static str {
        match self {
            MarkRefusal::NotDownloaded => "Nexus: вы ещё не скачивали этот мод с этого аккаунта",
            MarkRefusal::TooSoon => "Nexus: одобрить можно только через 15 минут после скачивания",
            MarkRefusal::OwnMod => "Nexus: свой мод одобрить нельзя",
            MarkRefusal::NoVersion => "Nexus: у мода не указана версия — впишите её в «Сведения» и повторите",
        }
    }
}

/// What went wrong talking to Nexus Mods or handling a download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NexusError {
    /// No API key is stored.
    NoKey,
    /// The key has an impossible shape (empty, too long, control characters).
    BadKeyFormat,
    /// HTTP 401: the key is wrong, revoked or expired.
    InvalidKey,
    /// HTTP 403 on a premium-only call (direct download without an nxm key).
    PremiumOnly,
    /// HTTP 403 on an nxm download link: another account's link or a stale key.
    LinkRejected,
    /// HTTP 403 otherwise (redacted server message, may be empty).
    Forbidden(String),
    /// HTTP 404: what was looked up (Russian, e.g. «мод 266»).
    NotFound(String),
    /// The nxm link (or the download link made from it) has expired.
    LinkExpired,
    /// An nxm link or mod URL of another game (its game domain).
    WrongGame(String),
    /// Not an nxm link / mod id / mod URL (Russian detail).
    BadLink(String),
    /// The nxm link was made by another Nexus account than the connected one.
    OtherAccount,
    /// HTTP 429, with the seconds to wait when Nexus said (`Retry-After`, `x-rl-*-reset`).
    RateLimited(Option<u64>),
    /// No connection (DNS, refused, TLS, proxy).
    Offline,
    /// The connection to a download server broke in the middle of a file.
    Interrupted,
    /// The server did not answer in time.
    Timeout,
    /// HTTP 5xx.
    Server(u16),
    /// Another unexpected status.
    Status(u16),
    /// The answer could not be read (Russian detail).
    BadResponse(String),
    /// The request could not be built (ureq's `Error::Http`: a URL or header the HTTP stack
    /// refuses); Russian reason, never the URL itself.
    Request(String),
    /// Windows Credential Manager failure (Russian detail).
    Credential(String),
    /// Writing the downloaded file failed (disk full, access denied...; Russian text, shown
    /// as is). Never a reason to try another download server.
    Disk(String),
    /// The file is already in the downloads folder (its archive name).
    AlreadyDownloaded(String),
    /// Download manager failure (Russian text, shown as is).
    Message(String),
    /// Nexus refused to change one mod's endorsement ([`MarkRefusal`]); other mods may go on.
    MarkRefused(MarkRefusal),
}

impl fmt::Display for NexusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use NexusError as E;
        match self {
            E::NoKey => f.write_str(
                "Аккаунт Nexus не подключён. Вставьте личный ключ API в «Настройки → Nexus Mods».",
            ),
            E::BadKeyFormat => f.write_str(
                "Это не похоже на ключ API Nexus. Скопируйте ключ целиком со страницы \
                 «API Keys» вашего аккаунта Nexus Mods.",
            ),
            E::InvalidKey => f.write_str(
                "Nexus Mods не принял ключ API (401): ключ неверный, отозван или устарел. \
                 Создайте новый ключ на странице аккаунта Nexus и подключите его снова.",
            ),
            E::PremiumOnly => f.write_str(PREMIUM_ONLY),
            E::LinkRejected => f.write_str(
                "Nexus Mods не принял ссылку на скачивание (403): возможно, она создана другим \
                 аккаунтом или уже устарела. Нажмите «Mod Manager Download» на сайте ещё раз.",
            ),
            E::Forbidden(msg) if msg.is_empty() => {
                f.write_str("Nexus Mods отказал в доступе (403).")
            }
            E::Forbidden(msg) => write!(f, "Nexus Mods отказал в доступе (403): {msg}"),
            E::NotFound(what) => write!(
                f,
                "На Nexus Mods не найден {what} (404): он удалён, скрыт автором или номер неверный."
            ),
            E::LinkExpired => f.write_str(LINK_EXPIRED),
            E::WrongGame(game) => write!(
                f,
                "Ссылка для другой игры: {game}. DXMod скачивает моды только для Skyrim Special Edition."
            ),
            E::BadLink(detail) => f.write_str(detail),
            E::OtherAccount => f.write_str(
                "Ссылка создана другим аккаунтом Nexus, а в DXMod подключён другой. Войдите на \
                 сайте тем же аккаунтом, что и в DXMod, и нажмите «Mod Manager Download» ещё раз.",
            ),
            E::RateLimited(Some(secs)) => write!(
                f,
                "Превышен лимит запросов к Nexus Mods (429). {}",
                try_again_in(*secs)
            ),
            E::RateLimited(None) => f.write_str(
                "Превышен лимит запросов к Nexus Mods (429). Подождите немного — лимит \
                 восстанавливается каждый час — и повторите.",
            ),
            E::Offline => f.write_str(
                "Нет связи с Nexus Mods. Проверьте подключение к интернету и повторите.",
            ),
            E::Interrupted => f.write_str(
                "Связь с сервером загрузки прервалась. Нажмите «Повторить» — загрузка продолжится \
                 с места остановки.",
            ),
            E::Timeout => f.write_str("Nexus Mods не ответил вовремя. Повторите чуть позже."),
            E::Server(code) => write!(
                f,
                "Сервер Nexus Mods временно недоступен (код {code}). Повторите чуть позже."
            ),
            E::Status(code) => write!(f, "Nexus Mods ответил неожиданным кодом {code}."),
            E::BadResponse(detail) => {
                write!(f, "Nexus Mods вернул ответ, который DXMod не смог прочитать ({detail}).")
            }
            E::Request(reason) => write!(
                f,
                "DXMod не смог отправить запрос на сервер Nexus: {reason}. Нажмите «Повторить»; \
                 если ошибка повторится, скачайте файл на сайте Nexus."
            ),
            E::Credential(detail) => {
                write!(f, "Диспетчер учётных данных Windows: {detail}")
            }
            E::Disk(text) | E::Message(text) => f.write_str(text),
            E::MarkRefused(r) => f.write_str(r.text()),
            E::AlreadyDownloaded(name) => write!(
                f,
                "Этот файл уже скачан: «{name}». Удалите его из загрузок, чтобы скачать заново."
            ),
        }
    }
}

impl std::error::Error for NexusError {}

impl NexusError {
    /// The key was refused: the account is not usable until the user acts.
    pub fn is_auth(&self) -> bool {
        matches!(self, NexusError::InvalidKey | NexusError::NoKey)
    }

    /// A network-level failure (the key may still be fine).
    pub fn is_network(&self) -> bool {
        matches!(
            self,
            NexusError::Offline | NexusError::Timeout | NexusError::Server(_) | NexusError::Interrupted
        )
    }

    /// A download from one server failed for a reason another server may not have: network
    /// and HTTP errors (connection, timeout, 5xx, 429, other statuses, an unreadable answer).
    /// Disk errors and everything about the file or the account are not.
    pub fn next_server_may_help(&self) -> bool {
        self.is_network()
            || matches!(
                self,
                NexusError::Status(_)
                    | NexusError::BadResponse(_)
                    | NexusError::RateLimited(_)
                    | NexusError::Request(_)
            )
    }

    /// [`NexusError::Request`] of an `http::Error` (ureq's `Error::Http`): the reason in Russian
    /// with the original words in brackets. `http::Error` texts are fixed phrases («invalid uri
    /// character»); anything that looks like an address is dropped all the same.
    pub(crate) fn from_http(e: &ureq::http::Error) -> NexusError {
        let raw = e.to_string();
        let ru = match raw.as_str() {
            "invalid uri character" => "в адресе загрузки недопустимый символ",
            "invalid scheme" | "scheme missing" | "scheme too long" => {
                "недопустимая схема адреса"
            }
            "invalid authority" | "authority missing" => "недопустимое имя сервера в адресе",
            "invalid port" => "недопустимый порт в адресе",
            "invalid format" => "адрес загрузки записан неверно",
            "uri too long" => "слишком длинный адрес загрузки",
            "empty string" => "пустой адрес загрузки",
            "path missing" | "path does not start with slash" => "неверный путь в адресе",
            "invalid HTTP header name" => "недопустимое имя заголовка",
            "failed to parse header value" => "недопустимое значение заголовка",
            _ => "запрос составлен неверно",
        };
        let looks_like_url = raw.contains("://") || raw.contains('?') || raw.contains('/');
        NexusError::Request(if looks_like_url || raw.is_empty() {
            ru.to_string()
        } else {
            format!("{ru} ({})", short(&raw))
        })
    }

    /// Maps a ureq transport error (no HTTP status: those are read by the caller).
    pub(crate) fn from_transport(e: &ureq::Error) -> NexusError {
        use ureq::Error as U;
        match e {
            U::StatusCode(code) => NexusError::Status(*code),
            U::Timeout(_) => NexusError::Timeout,
            U::HostNotFound
            | U::ConnectionFailed
            | U::Tls(_)
            | U::Io(_)
            | U::InvalidProxyUrl => NexusError::Offline,
            // Never the error text itself: some variants carry the URL (nxm key in the query).
            U::TooManyRedirects | U::RedirectFailed => {
                NexusError::BadResponse("неожиданное перенаправление".into())
            }
            U::BadUri(_) => NexusError::BadResponse("неверный адрес".into()),
            U::Protocol(_) => NexusError::BadResponse("ошибка протокола HTTP".into()),
            U::BodyExceedsLimit(_) => NexusError::BadResponse("слишком большой ответ".into()),
            U::Http(h) => NexusError::from_http(h),
            _ => NexusError::BadResponse("ошибка HTTP".into()),
        }
    }
}

/// First 160 characters, one line.
pub(crate) fn short(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 160 {
        let cut: String = one.chars().take(160).collect();
        format!("{cut}…")
    } else {
        one
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_of_the_new_errors() {
        assert_eq!(
            NexusError::AlreadyDownloaded("Mod-1-2.7z".into()).to_string(),
            "Этот файл уже скачан: «Mod-1-2.7z». Удалите его из загрузок, чтобы скачать заново."
        );
        assert_eq!(
            NexusError::RateLimited(Some(61)).to_string(),
            "Превышен лимит запросов к Nexus Mods (429). Попробуйте снова через 2 мин."
        );
        assert!(NexusError::RateLimited(None).to_string().starts_with("Превышен лимит запросов"));
        assert_eq!((wait_minutes(0), wait_minutes(60), wait_minutes(3600)), (1, 1, 60));
        assert!(NexusError::Interrupted.is_network());
        assert!(!NexusError::Disk("x".into()).is_network());
    }

    #[test]
    fn an_http_error_names_its_reason_in_russian() {
        let bad = "https://cdn.example/f/Unofficial Skyrim Patch.7z?md5=secret-token"
            .parse::<ureq::http::Uri>()
            .unwrap_err();
        let e = NexusError::from_transport(&ureq::Error::Http(ureq::http::Error::from(bad)));
        assert_eq!(
            e,
            NexusError::Request("в адресе загрузки недопустимый символ (invalid uri character)".into())
        );
        let text = e.to_string();
        assert_eq!(
            text,
            "DXMod не смог отправить запрос на сервер Nexus: в адресе загрузки недопустимый символ \
             (invalid uri character). Нажмите «Повторить»; если ошибка повторится, скачайте файл \
             на сайте Nexus."
        );
        assert!(!text.contains("secret-token") && !text.contains("cdn.example"));
        // Another server (another URL) may still work.
        assert!(e.next_server_may_help());
        // A header error.
        let h = ureq::http::header::HeaderName::from_bytes(b"bad name").unwrap_err();
        let e = NexusError::from_transport(&ureq::Error::Http(ureq::http::Error::from(h)));
        assert!(e.to_string().contains("недопустимое имя заголовка"), "{e}");
    }
}
