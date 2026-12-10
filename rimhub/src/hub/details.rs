use std::time::Duration;

use rimstack_core::rimworld::{steamapi, workshop};
use steamapi::{ApiKey, Call};
use workshop::Details;

use crate::workshop::key::{System, Vault};

pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .user_agent(format!(
            "{}/{}",
            crate::brand::NAME,
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .into()
}

pub(crate) fn key(kept: bool) -> Option<ApiKey> {
    kept.then(|| System.get().ok().flatten())
        .flatten()
        .and_then(|held| ApiKey::new(&held))
}

pub(super) fn keyless(ids: &[String]) -> Result<Vec<Details>, ()> {
    let agent = agent();
    let mut all = Vec::new();
    for batch in ids.chunks(100) {
        all.extend(workshop::fetch_batch(&agent, batch).map_err(|_| ())?);
    }
    Ok(all)
}

/// The key is a header on a fixed Steam API URL. Redirects are disabled and errors carry
/// no request or response text.
pub(crate) fn keyed(ids: &[String], key: &ApiKey) -> Result<Vec<Details>, ()> {
    let agent = agent();
    let mut all = Vec::new();
    for batch in ids.chunks(100) {
        all.extend(keyed_batch(&agent, &Call::GetDetails.url(), batch, key)?);
    }
    Ok(all)
}

fn keyed_batch(
    agent: &ureq::Agent,
    url: &str,
    ids: &[String],
    key: &ApiKey,
) -> Result<Vec<Details>, ()> {
    let mut answer = agent
        .get(url)
        .query("format", "json")
        .query("input_json", steamapi::get_details(ids).to_string())
        .header("x-webapi-key", key.reveal())
        .call()
        .map_err(|_| ())?;
    let text = answer
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| ())?;
    steamapi::parse_get_details(&text).map_err(|_| ())
}

pub(super) fn with_fallback(
    ids: &[String],
    key: Option<&ApiKey>,
    keyed: impl FnOnce(&[String], &ApiKey) -> Result<Vec<Details>, ()>,
    keyless: impl FnOnce(&[String]) -> Result<Vec<Details>, ()>,
) -> (Result<Vec<Details>, ()>, bool) {
    if let Some(key) = key {
        match keyed(ids, key) {
            Ok(answer) => (Ok(answer), false),
            Err(()) => (keyless(ids), true),
        }
    } else {
        (keyless(ids), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn a_refused_key_stays_in_the_api_request_header() {
        const ID: &str = "9182736401";
        const KEY: &str = "CANNED-KEY";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/details", listener.local_addr().unwrap());
        let api = || {
            let until = std::time::Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < until =>
                    {
                        std::thread::yield_now()
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
            let address = lines.next().unwrap();
            assert!(address.contains(ID));
            assert!(!address.contains(KEY));
            let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
            let sent = headers
                .iter()
                .filter(|line| line.contains(KEY))
                .collect::<Vec<_>>();
            assert_eq!(sent.len(), 1);
            assert_eq!(
                sent[0].to_ascii_lowercase(),
                format!("x-webapi-key: {}", KEY.to_ascii_lowercase())
            );
            stream
                .write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        };
        let (answer, fallback) = std::thread::scope(|scope| {
            scope.spawn(api);
            with_fallback(
                &[ID.into()],
                ApiKey::new(KEY).as_ref(),
                |ids, key| keyed_batch(&agent(), &endpoint, ids, key),
                |ids| {
                    assert_eq!(ids, [ID]);
                    steamapi::parse_get_details(r#"{"response":{"publishedfiledetails":[{"result":1,"publishedfileid":"9182736401","title":"Newsy","time_updated":44}]}}"#)
                        .map_err(|_| ())
                },
            )
        });
        assert!(fallback);
        assert_eq!(answer.unwrap()[0].updated, 44);
    }
}
