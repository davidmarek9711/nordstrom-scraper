# Nordstrom Scraper

A small Rust CLI that builds Nordstrom product, category, and brand lists from the site's **public XML sitemaps**.

Nordstrom's HTML pages and JSON APIs sit behind a bot-defense challenge, and `/api/*` is disallowed in `robots.txt`. The sitemaps are public and unchallenged, so this tool reads those instead of scraping product pages.

## Features

- Product list from `product-sitemap-*.xml` (id, name, URL, lastmod, images)
- Category URLs from the navigation sitemap
- Brand URLs from the brand sitemap
- JSON Lines or CSV output for products
- Filters by keyword, last-modified date, sitemap count, and result limit
- Polite defaults: delay between requests, limited concurrency, retries on 429/5xx

Product names are derived from URL slugs (`cape-maxi-dress` → `Cape Maxi Dress`). Sitemaps do not include the official product title, price, or stock.

## Requirements

- [Rust](https://rustup.rs/) (edition 2024)

## Build

```bash
cargo build --release
```

The binary is `target/release/nordstrom-scraper` (`nordstrom-scraper.exe` on Windows).

Or run without installing:

```bash
cargo run -- <command> [options]
```

## Usage

```text
nordstrom-scraper [OPTIONS] <COMMAND>

Commands:
  products    List products (id, name, url, lastmod, images)
  categories  List category (browse) pages from the navigation sitemap
  brands      List brand pages from the brand sitemap
```

Global options (defaults):

| Flag | Default | Meaning |
| --- | --- | --- |
| `--concurrency` | `2` | Parallel sitemap downloads |
| `--delay-ms` | `500` | Delay before each request, in milliseconds |
| `--retries` | `3` | Retries on network errors, 429, and 5xx |

### Products

```bash
# Full catalog as JSON Lines
cargo run --release -- products -o products.jsonl

# CSV instead
cargo run --release -- products -o products.csv -f csv

# Try a small slice first
cargo run --release -- products --max-sitemaps 1 --limit 50

# Filter by slug keywords (all must match) and lastmod
cargo run --release -- products -k maxi -k dress --since 2026-12-01
```

Product options:

| Flag | Default | Meaning |
| --- | --- | --- |
| `-o, --out` | `products.jsonl` | Output file |
| `-f, --format` | `jsonl` | `jsonl` or `csv` |
| `--max-sitemaps` | all | Only read the first N product sitemaps (~10,000 products each) |
| `-k, --keyword` | none | Keep products whose URL slug contains **all** of these words |
| `--since` | none | Keep products with `lastmod >= YYYY-MM-DD` |
| `--limit` | none | Stop after writing N products |

JSON Lines records include `id`, `name`, `slug`, `url`, `lastmod`, `image`, `image_count`, `images`, and `source_sitemap`. CSV writes a shorter set of columns (the first image only, no `images` array).

### Categories and brands

```bash
cargo run --release -- categories -o categories.txt
cargo run --release -- brands -o brands.txt
```

Both write one URL per line.

## How it works

1. Download `https://www.nordstrom.com/sitemap.xml`
2. For products, follow every child sitemap whose URL contains `/product-sitemap`
3. Parse each `<url>` entry, keep URLs shaped like `/s/<slug>/<id>`, and write the result

Requests use a delay, gzip/brotli, and backoff retries. If a sitemap returns a bot-challenge page or fails after retries, that file is skipped (products) or the command exits with an error (index / categories / brands).

## Tests

```bash
cargo test
```

## License

Use of Nordstrom content is subject to Nordstrom's terms of use. This project is for working with publicly listed sitemap URLs.
