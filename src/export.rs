use crate::{campsite::MatchedCampsite, config::ExportFormat, gpx::GpxTrack};
use serde::Serialize;
use std::fmt::Write;

#[derive(Serialize)]
struct ExportRow<'a> {
    route_km: f64,
    detour_km: f64,
    side: &'a str,
    #[serde(skip)]
    side_short: &'a str,
    name: &'a str,
    phone: Option<&'a str>,
    email: Option<&'a str>,
    website: Option<&'a str>,
    full_address: Option<String>,
    address: Option<&'a str>,
    postcode: Option<&'a str>,
    city: Option<&'a str>,
    stars: Option<u8>,
    municipal: bool,
    opening_hours: Option<String>,
    lat: f64,
    lon: f64,
    source: &'a str,
    osm_url: Option<&'a str>,
}

impl<'a> ExportRow<'a> {
    fn from_match(m: &'a MatchedCampsite) -> Self {
        let c = &m.campsite;
        Self {
            route_km: (m.route_km * 10.0).round() / 10.0,
            detour_km: (m.detour_km * 100.0).round() / 100.0,
            side: m.side.label(),
            side_short: m.side.short(),
            name: &c.name,
            phone: c.phone.as_deref(),
            email: c.email.as_deref(),
            website: c.website.as_deref(),
            full_address: c.full_address(),
            address: c.address.as_deref(),
            postcode: c.postcode.as_deref(),
            city: c.city.as_deref(),
            stars: c.stars,
            municipal: c.municipal,
            opening_hours: c.opening_summary(),
            lat: c.lat,
            lon: c.lon,
            source: c.source.label(),
            osm_url: c.osm_url.as_deref(),
        }
    }
}

pub fn format_export(
    format: ExportFormat,
    track: &GpxTrack,
    radius_km: f64,
    matches: &[MatchedCampsite],
) -> String {
    match format {
        ExportFormat::Csv => to_csv(matches),
        ExportFormat::Gpx => to_gpx_waypoints(&track.name, matches),
        ExportFormat::Markdown => to_markdown(track, radius_km, matches),
        ExportFormat::Json => to_json(matches),
    }
}

pub fn suggested_filename(track: &GpxTrack, format: ExportFormat) -> String {
    let stem = track
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&track.name);
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "{}-campsites.{}",
        safe.trim_matches('-'),
        format.extension()
    )
}

pub fn to_csv(matches: &[MatchedCampsite]) -> String {
    let mut out = String::from(
        "route_km,detour_km,side,name,phone,full_address,address,postcode,city,stars,municipal,website,email,opening_hours,lat,lon,source\n",
    );
    for row in matches.iter().map(ExportRow::from_match) {
        let stars = row.stars.map(|s| s.to_string()).unwrap_or_default();
        let fields = [
            format!("{:.1}", row.route_km),
            format!("{:.2}", row.detour_km),
            row.side.to_owned(),
            row.name.to_owned(),
            row.phone.unwrap_or_default().to_owned(),
            row.full_address.unwrap_or_default(),
            row.address.unwrap_or_default().to_owned(),
            row.postcode.unwrap_or_default().to_owned(),
            row.city.unwrap_or_default().to_owned(),
            stars,
            if row.municipal { "yes" } else { "no" }.to_owned(),
            row.website.unwrap_or_default().to_owned(),
            row.email.unwrap_or_default().to_owned(),
            row.opening_hours.unwrap_or_default(),
            format!("{:.6}", row.lat),
            format!("{:.6}", row.lon),
            row.source.to_owned(),
        ];
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_csv_field(&mut out, field);
        }
        out.push('\n');
    }
    out
}

fn push_csv_field(out: &mut String, field: &str) {
    if field.contains([',', '"', '\n', '\r']) {
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(field);
    }
}

pub fn to_gpx_waypoints(track_name: &str, matches: &[MatchedCampsite]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <gpx version=\"1.1\" creator=\"camping\" xmlns=\"http://www.topografix.com/GPX/1/1\">\n\
           <metadata>\n",
    );
    let _ = writeln!(
        out,
        "    <name>{} — Campsites</name>",
        escape_xml(track_name)
    );
    out.push_str("  </metadata>\n");

    for row in matches.iter().map(ExportRow::from_match) {
        let _ = writeln!(out, "  <wpt lat=\"{:.6}\" lon=\"{:.6}\">", row.lat, row.lon);
        let _ = writeln!(out, "    <name>{}</name>", escape_xml(row.name));

        let mut cmt_parts = vec![format!(
            "km {:.1} (+{:.1} km {})",
            row.route_km, row.detour_km, row.side_short
        )];
        if let Some(phone) = row.phone {
            cmt_parts.push(format!("Tel: {phone}"));
        }
        if let Some(addr) = row.full_address.as_deref() {
            cmt_parts.push(addr.to_owned());
        }
        if let Some(stars) = row.stars {
            cmt_parts.push(format!("{stars}*"));
        }
        let _ = writeln!(out, "    <cmt>{}</cmt>", escape_xml(&cmt_parts.join(" | ")));

        let mut desc_lines = Vec::new();
        if let Some(phone) = row.phone {
            desc_lines.push(format!("Phone: {phone}"));
        }
        if let Some(addr) = row.full_address.as_deref() {
            desc_lines.push(format!("Address: {addr}"));
        }
        if let Some(email) = row.email {
            desc_lines.push(format!("Email: {email}"));
        }
        if let Some(website) = row.website {
            desc_lines.push(format!("Website: {website}"));
        }
        if let Some(hours) = row.opening_hours.as_deref() {
            desc_lines.push(format!("Open: {hours}"));
        }
        desc_lines.push(format!("Source: {}", row.source));
        let _ = writeln!(
            out,
            "    <desc>{}</desc>",
            escape_xml(&desc_lines.join("\n"))
        );

        if let Some(website) = row.website {
            let _ = writeln!(out, "    <link href=\"{}\"/>", escape_xml(website));
        }
        out.push_str("    <sym>Campground</sym>\n");
        out.push_str("  </wpt>\n");
    }

    out.push_str("</gpx>\n");
    out
}

pub fn to_markdown(track: &GpxTrack, radius_km: f64, matches: &[MatchedCampsite]) -> String {
    let with_phone = matches.iter().filter(|m| m.campsite.has_phone()).count();
    let mut out = String::new();
    let _ = writeln!(out, "# Campsites along {}", track.name);
    let _ = writeln!(
        out,
        "\nRoute: {:.1} km · Corridor: ±{:.1} km · {} campsites ({} with phone)\n",
        track.total_km,
        radius_km,
        matches.len(),
        with_phone
    );
    out.push_str("| km | Detour | Campsite | Phone | Address | Open | Stars | Website |\n");
    out.push_str("|---:|---:|---|---|---|---|---:|---|\n");
    for row in matches.iter().map(ExportRow::from_match) {
        let phone = row.phone.unwrap_or("—");
        let address = row.full_address.as_deref().unwrap_or("—");
        let open = row.opening_hours.as_deref().unwrap_or("—");
        let stars = row
            .stars
            .map(|n| "★".repeat(usize::from(n)))
            .unwrap_or_else(|| "—".into());
        let website = row
            .website
            .map(|u| format!("[link]({u})"))
            .unwrap_or_else(|| "—".into());
        let _ = writeln!(
            out,
            "| {:.1} | +{:.1} km ({}) | {} | {} | {} | {} | {} | {} |",
            row.route_km,
            row.detour_km,
            row.side_short,
            escape_md(row.name),
            escape_md(phone),
            escape_md(address),
            escape_md(open),
            stars,
            website,
        );
    }
    out
}

pub fn to_json(matches: &[MatchedCampsite]) -> String {
    let rows: Vec<ExportRow<'_>> = matches.iter().map(ExportRow::from_match).collect();
    serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into())
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn escape_md(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        campsite::{Campsite, DataSource},
        gpx::{Side, parse_gpx},
    };

    fn fixture() -> (GpxTrack, Vec<MatchedCampsite>) {
        let gpx = r#"<gpx version="1.1"><trk><name>Loire &amp; Co</name><trkseg>
            <trkpt lat="47.5" lon="1.2"/><trkpt lat="47.5" lon="1.4"/>
        </trkseg></trk></gpx>"#;
        let track = parse_gpx(gpx, "loire").unwrap();
        let matches = vec![MatchedCampsite {
            campsite: Campsite {
                id: "osm:way:1".into(),
                name: "Camping \"Les Cèdres\", Loire".into(),
                lat: 47.5179,
                lon: 1.2481,
                phone: Some("+33 2 54 20 46 96".into()),
                email: Some("hello@cedres.fr".into()),
                website: Some("https://cedres.fr?a=1&b=2".into()),
                address: Some("10 Rue du Bac".into()),
                postcode: Some("41150".into()),
                city: Some("Chaumont-sur-Loire".into()),
                stars: Some(3),
                municipal: true,
                tents: Some(true),
                campervan_only: false,
                opening_hours: Some("Apr-Oct".into()),
                opening_periods: Vec::new(),
                source: DataSource::Merged,
                osm_url: Some("https://www.openstreetmap.org/way/1".into()),
            },
            route_km: 4.2,
            detour_km: 1.15,
            side: Side::Left,
        }];
        (track, matches)
    }

    #[test]
    fn every_export_format_includes_phone_full_address_and_opening_hours() {
        let (track, matches) = fixture();
        let csv = to_csv(&matches);
        assert!(csv.contains("+33 2 54 20 46 96"));
        assert!(csv.contains("\"10 Rue du Bac, 41150 Chaumont-sur-Loire\""));
        assert!(csv.contains("Apr-Oct"));
        assert!(csv.contains("\"Camping \"\"Les Cèdres\"\", Loire\""));

        let xml = to_gpx_waypoints(&track.name, &matches);
        let doc = roxmltree::Document::parse(&xml).expect("valid GPX XML");
        let wpt = doc
            .descendants()
            .find(|n| n.tag_name().name() == "wpt")
            .unwrap();
        let cmt = wpt
            .children()
            .find(|n| n.tag_name().name() == "cmt")
            .and_then(|n| n.text())
            .unwrap();
        assert!(cmt.contains("+33 2 54 20 46 96"));
        assert!(cmt.contains("10 Rue du Bac, 41150 Chaumont-sur-Loire"));

        let md = to_markdown(&track, 5.0, &matches);
        assert!(md.contains("+33 2 54 20 46 96"));
        assert!(md.contains("10 Rue du Bac, 41150 Chaumont-sur-Loire"));
        assert!(md.contains("Apr-Oct"));

        let json = to_json(&matches);
        assert!(json.contains("\"+33 2 54 20 46 96\""));
        assert!(json.contains("\"full_address\": \"10 Rue du Bac, 41150 Chaumont-sur-Loire\""));
        assert!(json.contains("\"opening_hours\": \"Apr-Oct\""));
    }
}
