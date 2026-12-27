use std::fmt;
use std::net::SocketAddrV4;
use std::time::Duration;

use roxmltree::Document;

const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESPONSE: u64 = 1024 * 1024;
const MAX_NODES: u32 = 20_000;

#[derive(Debug)]
pub enum Error {
    /// The device could not be reached or did not answer in time.
    Unreachable(String),
    /// The device answered, but not as a Sonos player does.
    NotSonos(String),
    /// The player refused the action, with its UPnP error code.
    Refused { action: &'static str, code: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "no answer: {why}"),
            Self::NotSonos(why) => write!(f, "not a Sonos player: {why}"),
            Self::Refused { action, code } => {
                write!(f, "the speaker refused {action} (UPnP error {code})")
            }
        }
    }
}

impl std::error::Error for Error {}

pub(super) struct Service {
    pub path: &'static str,
    pub urn: &'static str,
}

/// The result of one action: the text of its named output arguments.
pub(super) struct Reply(String);

impl Reply {
    pub fn get(&self, name: &str) -> Result<String, Error> {
        let document = parse(&self.0)?;
        document
            .descendants()
            .find(|node| node.tag_name().name() == name)
            .map(|node| node.text().unwrap_or_default().to_owned())
            .ok_or_else(|| Error::NotSonos(format!("the reply has no {name}")))
    }
}

pub(super) fn parse(xml: &str) -> Result<Document<'_>, Error> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..Default::default()
    };
    Document::parse_with_options(xml, options)
        .map_err(|error| Error::NotSonos(format!("invalid XML: {error}")))
}

pub(super) fn call(
    speaker: SocketAddrV4,
    service: &Service,
    action: &'static str,
    arguments: &[(&str, &str)],
) -> Result<Reply, Error> {
    let urn = service.urn;
    let arguments: String = arguments
        .iter()
        .map(|(name, value)| format!("<{name}>{}</{name}>", escape(value)))
        .collect();
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{urn}\">{arguments}</u:{action}></s:Body></s:Envelope>"
    );

    // LAN control traffic must not go through a proxy or follow redirects.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(format!("http://{speaker}{}", service.path))
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{urn}#{action}\""))
        .send(body)
        .map_err(|error| Error::Unreachable(error.to_string()))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE)
        .read_to_string()
        .map_err(|error| Error::Unreachable(error.to_string()))?;

    let reply = Reply(text);
    match status {
        200 => Ok(reply),
        500 => Err(match reply.get("errorCode") {
            Ok(code) => Error::Refused { action, code },
            Err(error) => error,
        }),
        _ => Err(Error::NotSonos(format!("HTTP status {status}"))),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_declarations_are_rejected() {
        let bomb = "<!DOCTYPE a [<!ENTITY x \"boom\">]><a>&x;</a>";
        assert!(parse(bomb).is_err());
    }

    #[test]
    fn arguments_survive_escaping() {
        let value = "http://h/a?b=1&c=<\">";
        let xml = format!("<a>{}</a>", escape(value));
        assert_eq!(parse(&xml).unwrap().root_element().text(), Some(value));
    }
}
