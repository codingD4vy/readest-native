//! What the services a reader connects are asked with.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::{collections::BTreeMap, sync::LazyLock, time::Duration};
use ureq::tls::TlsConfig;

fn make(self_signed: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(concat!("Readest-Native/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .tls_config(TlsConfig::builder().disable_verification(self_signed).build())
        .build()
        .into()
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| make(false));
/// Only for a server of which its reader said that its certificate is their own.
static TRUSTING: LazyLock<ureq::Agent> = LazyLock::new(|| make(true));

pub fn agent(self_signed: bool) -> &'static ureq::Agent {
    if self_signed { &TRUSTING } else { &AGENT }
}

const PLAIN: AsciiSet = NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');

/// As it goes into an address: `encodeURIComponent`.
pub fn encoded(text: &str) -> String {
    utf8_percent_encode(text, &PLAIN).to_string()
}

/// What a server answers.
pub type Answer = Result<ureq::http::Response<ureq::Body>, String>;

/// More headers a server wants, by name.
pub type Headers = BTreeMap<String, String>;

/// Headers as they are typed, one on a line.
pub fn headers(typed: &str) -> Result<Headers, String> {
    let mut out = Headers::new();
    for (i, line) in typed.lines().map(str::trim).enumerate().filter(|l| !l.1.is_empty()) {
        let n = i + 1;
        let Some((name, value)) = line.split_once(':').filter(|s| !s.0.is_empty()) else {
            return Err(format!("Custom header line {n} must use the format \"Header-Name: value\"."));
        };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || value.is_empty() {
            return Err(format!("Custom header line {n} must include both a name and a value."));
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)) {
            return Err(format!("Custom header line {n} has an invalid header name."));
        }
        out.insert(name.into(), value.into());
    }
    Ok(out)
}

pub fn typed(headers: &Headers) -> String {
    headers.iter().map(|(name, value)| format!("{name}: {value}")).collect::<Vec<_>>().join("\n")
}
