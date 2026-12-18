//! Streaming parsers for sitemap index files and URL-set sitemaps.

use anyhow::{Context, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::Serialize;

/// One `<url>` entry of a URL-set sitemap.
#[derive(Debug, Default, Clone)]
pub struct UrlEntry {
    pub loc: String,
    pub lastmod: Option<String>,
    pub images: Vec<String>,
}

/// A product, derived from a product-sitemap entry.
#[derive(Debug, Clone, Serialize)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub url: String,
    pub lastmod: Option<String>,
    pub image: Option<String>,
    pub image_count: usize,
    pub images: Vec<String>,
    pub source_sitemap: String,
}

/// Which XML element's text we are currently reading.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    None,
    Loc,
    LastMod,
    ImageLoc,
}

/// Parses a `<sitemapindex>` and returns the child sitemap URLs.
pub fn parse_index(xml: &str) -> Result<Vec<String>> {
    Ok(parse_urlset(xml)?.into_iter().map(|e| e.loc).collect())
}

/// Parses a `<urlset>` (or `<sitemapindex>`: `<sitemap>` is treated like `<url>`).
pub fn parse_urlset(xml: &str) -> Result<Vec<UrlEntry>> {
    let mut reader = Reader::from_str(xml);

    let mut out = Vec::new();
    let mut current: Option<UrlEntry> = None;
    let mut in_image = false;
    let mut field = Field::None;
    // Text of the current field. quick-xml emits entities (`&amp;`) as separate
    // GeneralRef events, so the pieces are joined here and committed on the end tag.
    let mut buf = String::new();

    loop {
        match reader.read_event().context("malformed sitemap XML")? {
            Event::Start(e) => {
                buf.clear();
                match e.local_name().as_ref() {
                    "url" | "sitemap" => current = Some(UrlEntry::default()),
                    "image" => in_image = true,
                    "loc" if in_image => field = Field::ImageLoc,
                    "loc" => field = Field::Loc,
                    "lastmod" => field = Field::LastMod,
                    _ => field = Field::None,
                }
            }
            Event::End(e) => {
                if let Some(entry) = current.as_mut() {
                    let text = buf.trim().to_string();
                    match field {
                        Field::Loc => entry.loc = text,
                        Field::LastMod => entry.lastmod = Some(text),
                        Field::ImageLoc => entry.images.push(text),
                        Field::None => {}
                    }
                }
                field = Field::None;
                buf.clear();
                match e.local_name().as_ref() {
                    "url" | "sitemap" => {
                        if let Some(entry) = current.take().filter(|e| !e.loc.is_empty()) {
                            out.push(entry);
                        }
                    }
                    "image" => in_image = false,
                    _ => {}
                }
            }
            Event::Text(t) if field != Field::None => buf.push_str(&t),
            Event::CData(t) if field != Field::None => buf.push_str(&t),
            Event::GeneralRef(r) if field != Field::None => {
                if let Some(c) = r.resolve_char_ref()? {
                    buf.push(c);
                } else {
                    buf.push_str(match r.as_ref() {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Turns `https://www.nordstrom.com/s/cape-maxi-dress/8677349` into a Product.
/// Returns None for URLs that do not follow the `/s/<slug>/<id>` shape.
pub fn to_product(entry: UrlEntry, source_sitemap: &str) -> Option<Product> {
    let path = entry.loc.split(['?', '#']).next()?;
    let mut parts = path.trim_end_matches('/').rsplit('/');
    let id = parts.next()?.to_string();
    let slug = parts.next()?.to_string();
    if parts.next()? != "s" || !id.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(Product {
        name: humanize(&slug),
        image: entry.images.first().cloned(),
        image_count: entry.images.len(),
        images: entry.images,
        url: entry.loc,
        lastmod: entry.lastmod,
        id,
        slug,
        source_sitemap: source_sitemap.to_string(),
    })
}

/// `cape-maxi-dress` -> `Cape Maxi Dress` (best effort; the sitemap has no real title).
fn humanize(slug: &str) -> String {
    slug.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:image="http://www.google.com/schemas/sitemap-image/1.1">
  <url>
    <loc>https://www.nordstrom.com/s/cape-maxi-dress/8677349</loc>
    <lastmod>2026-12-17</lastmod>
    <image:image><image:loc>https://n.nordstrommedia.com/it/a.jpeg</image:loc></image:image>
    <image:image><image:loc>https://n.nordstrommedia.com/it/b.jpeg</image:loc></image:image>
  </url>
  <url><loc>https://www.nordstrom.com/browse/women?a=1&amp;b=2</loc></url>
</urlset>"#;

    #[test]
    fn parses_products() {
        let entries = parse_urlset(SAMPLE).unwrap();
        assert_eq!(entries.len(), 2);
        let p = to_product(entries[0].clone(), "x").unwrap();
        assert_eq!(p.id, "8677349");
        assert_eq!(p.name, "Cape Maxi Dress");
        assert_eq!(p.lastmod.as_deref(), Some("2026-12-17"));
        assert_eq!(p.images.len(), 2);
        assert_eq!(entries[1].loc, "https://www.nordstrom.com/browse/women?a=1&b=2");
        assert!(to_product(entries[1].clone(), "x").is_none());
    }

    #[test]
    fn parses_index() {
        let xml = r#"<sitemapindex><sitemap><loc>https://a/product-sitemap-1.xml</loc><lastmod>2026-01-01</lastmod></sitemap></sitemapindex>"#;
        assert_eq!(parse_index(xml).unwrap(), vec!["https://a/product-sitemap-1.xml"]);
    }
}
