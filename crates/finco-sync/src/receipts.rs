//! Fetching online receipts (what they mean is `finco_core::receipt`).

use std::time::Duration;

use anyhow::{anyhow, Result};
use finco_core::receipt::{Receipt, API, HEADERS, TELEBIRR_PAGE};

/// The receipt's text (JSON or HTML), `None` if there is no such receipt, or
/// an error to retry later (offline, server trouble).
pub fn fetch(receipt: &Receipt) -> Result<Option<String>> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build();
    let (bank, req) = match receipt {
        Receipt::Cbe(id) => {
            ("CBE", HEADERS.iter().fold(agent.get(&format!("{API}{id}")), |r, (k, v)| r.set(k, v)))
        }
        Receipt::Telebirr(id) => ("telebirr", agent.get(&format!("{TELEBIRR_PAGE}{id}"))),
    };
    match req.call() {
        Ok(resp) => Ok(Some(resp.into_string()?)),
        Err(ureq::Error::Status(404 | 400 | 422, _)) => Ok(None),
        Err(ureq::Error::Status(code, _)) => Err(anyhow!("{bank} receipt: HTTP {code}")),
        Err(e) => Err(anyhow!(e).context(format!("can't reach {bank}"))),
    }
}
