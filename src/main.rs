//! Request-based Nordstrom product-list scraper.
//!
//! Nordstrom's HTML pages and JSON APIs sit behind an F5 Shape bot-defense
//! challenge (and /api/* is disallowed in robots.txt). The public XML sitemaps
//! are allowed and unchallenged, so this tool builds the product list from them.

mod http;
mod sitemap;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use futures::{StreamExt, stream};
use http::Http;
use sitemap::Product;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::time::Duration;

const SITEMAP_INDEX: &str = "https://www.nordstrom.com/sitemap.xml";

#[derive(Parser)]
#[command(version, about = "Scrape Nordstrom product lists from its public sitemaps")]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// Parallel sitemap downloads.
    #[arg(long, default_value_t = 2, global = true)]
    concurrency: usize,

    /// Delay before each request, in milliseconds.
    #[arg(long, default_value_t = 500, global = true)]
    delay_ms: u64,

    /// Retries on network errors, 429 and 5xx.
    #[arg(long, default_value_t = 3, global = true)]
    retries: u32,
}

#[derive(Subcommand)]
enum Command {
    /// List products (id, name, url, lastmod, images).
    Products {
        /// Output file. Extension does not matter; see --format.
        #[arg(short, long, default_value = "products.jsonl")]
        out: PathBuf,
        #[arg(short, long, value_enum, default_value_t = Format::Jsonl)]
        format: Format,
        /// Only read the first N product sitemaps (each has ~10,000 products).
        #[arg(long)]
        max_sitemaps: Option<usize>,
        /// Keep products whose URL slug contains ALL of these words (e.g. -k maxi -k dress).
        #[arg(short, long = "keyword")]
        keywords: Vec<String>,
        /// Keep products with lastmod >= this date (YYYY-MM-DD).
        #[arg(long)]
        since: Option<String>,
        /// Stop after writing N products.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// List category (browse) pages from the navigation sitemap.
    Categories {
        #[arg(short, long, default_value = "categories.txt")]
        out: PathBuf,
    },
    /// List brand pages from the brand sitemap.
    Brands {
        #[arg(short, long, default_value = "brands.txt")]
        out: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Jsonl,
    Csv,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let http = Http::new(cli.retries, Duration::from_millis(cli.delay_ms), Duration::from_secs(60))?;

    eprintln!("fetching sitemap index {SITEMAP_INDEX}");
    let index = sitemap::parse_index(&http.get_text(SITEMAP_INDEX).await?)?;

    match cli.command {
        Command::Products { out, format, max_sitemaps, keywords, since, limit } => {
            let mut sitemaps: Vec<String> =
                index.into_iter().filter(|u| u.contains("/product-sitemap")).collect();
            sitemaps.sort_by_key(|u| sitemap_number(u));
            if let Some(n) = max_sitemaps {
                sitemaps.truncate(n);
            }
            eprintln!("{} product sitemaps to read", sitemaps.len());

            let keywords: Vec<String> = keywords.iter().map(|k| k.to_lowercase()).collect();
            let keep = |p: &Product| {
                keywords.iter().all(|k| p.slug.contains(k.as_str()))
                    && since.as_ref().is_none_or(|s| p.lastmod.as_ref().is_some_and(|m| m >= s))
            };

            let mut writer = Writer::new(&out, format)?;
            let mut results = stream::iter(sitemaps.iter().cloned())
                .map(|url| {
                    let http = &http;
                    async move {
                        let xml = http.get_text(&url).await;
                        (url, xml)
                    }
                })
                .buffered(cli.concurrency.max(1));

            let mut done = 0;
            while let Some((url, xml)) = results.next().await {
                done += 1;
                let entries = match xml.and_then(|x| sitemap::parse_urlset(&x)) {
                    Ok(e) => e,
                    Err(e) => {
                        eprintln!("[{done}/{}] skipped: {e:#}", sitemaps.len());
                        continue;
                    }
                };
                let name = url.rsplit('/').next().unwrap_or(&url).to_string();
                let before = writer.count;
                for p in entries.into_iter().filter_map(|e| sitemap::to_product(e, &name)) {
                    if keep(&p) {
                        writer.write(&p)?;
                        if limit.is_some_and(|l| writer.count >= l) {
                            break;
                        }
                    }
                }
                eprintln!(
                    "[{done}/{}] {name}: +{} (total {})",
                    sitemaps.len(),
                    writer.count - before,
                    writer.count
                );
                if limit.is_some_and(|l| writer.count >= l) {
                    break;
                }
            }
            let count = writer.count;
            writer.finish()?;
            eprintln!("wrote {count} products to {}", out.display());
        }
        Command::Categories { out } => {
            let urls = collect_urls(&http, &index, "/navigation-sitemap.xml").await?;
            write_lines(&out, &urls)?;
        }
        Command::Brands { out } => {
            let urls = collect_urls(&http, &index, "/ncom-brand-sitemap.xml").await?;
            write_lines(&out, &urls)?;
        }
    }
    Ok(())
}

fn sitemap_number(url: &str) -> u32 {
    url.rsplit('-').next().and_then(|s| s.trim_end_matches(".xml").parse().ok()).unwrap_or(u32::MAX)
}

async fn collect_urls(http: &Http, index: &[String], suffix: &str) -> Result<Vec<String>> {
    let url = index
        .iter()
        .find(|u| u.ends_with(suffix))
        .with_context(|| format!("no sitemap ending in {suffix} in the index"))?;
    let entries = sitemap::parse_urlset(&http.get_text(url).await?)?;
    Ok(entries.into_iter().map(|e| e.loc).collect())
}

fn write_lines(path: &PathBuf, lines: &[String]) -> Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    for l in lines {
        writeln!(w, "{l}")?;
    }
    w.flush()?;
    eprintln!("wrote {} urls to {}", lines.len(), path.display());
    Ok(())
}

/// Streams products to disk as JSON Lines or CSV.
struct Writer {
    inner: WriterKind,
    count: usize,
}

enum WriterKind {
    Jsonl(BufWriter<File>),
    Csv(csv::Writer<File>),
}

impl Writer {
    fn new(path: &PathBuf, format: Format) -> Result<Self> {
        let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
        let inner = match format {
            Format::Jsonl => WriterKind::Jsonl(BufWriter::new(file)),
            Format::Csv => {
                let mut w = csv::Writer::from_writer(file);
                w.write_record(["id", "name", "slug", "url", "lastmod", "image", "image_count", "source_sitemap"])?;
                WriterKind::Csv(w)
            }
        };
        Ok(Self { inner, count: 0 })
    }

    fn write(&mut self, p: &Product) -> Result<()> {
        match &mut self.inner {
            WriterKind::Jsonl(w) => {
                serde_json::to_writer(&mut *w, p)?;
                w.write_all(b"\n")?;
            }
            WriterKind::Csv(w) => w.write_record([
                p.id.as_str(),
                &p.name,
                &p.slug,
                &p.url,
                p.lastmod.as_deref().unwrap_or(""),
                p.image.as_deref().unwrap_or(""),
                &p.image_count.to_string(),
                &p.source_sitemap,
            ])?,
        }
        self.count += 1;
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self.inner {
            WriterKind::Jsonl(mut w) => w.flush()?,
            WriterKind::Csv(mut w) => w.flush()?,
        }
        Ok(())
    }
}
