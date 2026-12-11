use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;

#[derive(Debug, PartialEq)]
pub enum NetErr {
    Status(u16, String),
    Transport(String),
    Parse(String),
}

impl std::fmt::Display for NetErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetErr::Status(c, _) => write!(f, "HTTP {c}"),
            NetErr::Transport(e) => write!(f, "network: {e}"),
            NetErr::Parse(e) => write!(f, "parse: {e}"),
        }
    }
}

pub fn agent() -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent("Glance/0.2");
    if let Ok(tls) = native_tls::TlsConnector::new() {
        b = b.tls_connector(Arc::new(tls));
    }
    b.build()
}

pub fn call(req: ureq::Request, body: Option<Body>) -> Result<String, NetErr> {
    let res = match body {
        None => req.call(),
        Some(Body::Form(f)) => req.send_form(&f),
        Some(Body::Json(j)) => req.send_json(j),
        Some(Body::Empty) => req.send_bytes(&[]),
    };
    match res {
        Ok(r) => r
            .into_string()
            .map_err(|e| NetErr::Transport(e.kind().to_string())),
        Err(ureq::Error::Status(code, r)) => Err(NetErr::Status(
            code,
            r.into_string()
                .unwrap_or_default()
                .chars()
                .take(2000)
                .collect(),
        )),
        Err(ureq::Error::Transport(t)) => Err(NetErr::Transport(t.kind().to_string())),
    }
}

pub enum Body<'a> {
    Form(Vec<(&'a str, &'a str)>),
    Json(serde_json::Value),
    Empty,
}

pub fn parse<T: DeserializeOwned>(text: &str) -> Result<T, NetErr> {
    serde_json::from_str(text).map_err(|e| {
        NetErr::Parse(format!(
            "{:?} at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ))
    })
}
