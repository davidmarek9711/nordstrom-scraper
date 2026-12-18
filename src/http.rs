//! HTTP client with retries, backoff, and a polite delay between requests.

use anyhow::{Result, anyhow, bail};
use std::time::Duration;

const USER_AGENT: &str = concat!("nordstrom-sitemap-scraper/", env!("CARGO_PKG_VERSION"));

pub struct Http {
    client: reqwest::Client,
    retries: u32,
    delay: Duration,
}

impl Http {
    pub fn new(retries: u32, delay: Duration, timeout: Duration) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(timeout)
            .gzip(true)
            .brotli(true)
            .build()?;
        Ok(Self { client, retries, delay })
    }

    /// GETs a URL as text, retrying on network errors, 429 and 5xx.
    pub async fn get_text(&self, url: &str) -> Result<String> {
        let mut attempt = 0;
        loop {
            tokio::time::sleep(self.delay).await;
            let result = self.client.get(url).send().await;
            let retryable_err = match result {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        let body = resp.text().await?;
                        // Nordstrom's F5 Shape bot defense serves an HTML JS challenge
                        // instead of the real content. A plain HTTP client cannot pass it.
                        if body.contains("istlWasHere") {
                            bail!("{url}: blocked by bot-defense challenge page");
                        }
                        return Ok(body);
                    }
                    if status.as_u16() == 429 || status.is_server_error() {
                        anyhow!("{url}: HTTP {status}")
                    } else {
                        bail!("{url}: HTTP {status}");
                    }
                }
                Err(e) => anyhow!("{url}: {e}"),
            };
            attempt += 1;
            if attempt > self.retries {
                return Err(retryable_err);
            }
            let backoff = Duration::from_secs(2u64.pow(attempt.min(5)));
            eprintln!("  retry {attempt}/{} in {backoff:?}: {retryable_err}", self.retries);
            tokio::time::sleep(backoff).await;
        }
    }
}
