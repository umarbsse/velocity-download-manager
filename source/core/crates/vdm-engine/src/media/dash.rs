//! MPEG-DASH (MPD) manifest parsing for on-demand content.
//!
//! Supported: SegmentTemplate ($Number$ / $Time$ with SegmentTimeline,
//! `%0Nd` widths), SegmentList, SegmentBase / plain BaseURL (single file),
//! BaseURL inheritance. Live (`type="dynamic"`) manifests and multi-period
//! content beyond the first period are reported as unsupported/limited.

use roxmltree::{Document, Node};

use super::{resolve, ByteRange, SegmentRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    Video,
    Audio,
    Text,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Representation {
    pub id: String,
    pub kind: ContentKind,
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codecs: Option<String>,
    pub mime: Option<String>,
    pub language: Option<String>,
    pub init: Option<SegmentRef>,
    pub segments: Vec<SegmentRef>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mpd {
    pub duration: Option<f64>,
    pub live: bool,
    pub drm: bool,
    pub representations: Vec<Representation>,
}

/// ISO 8601 duration such as `PT1H2M3.5S` or `P1DT2H` → seconds.
/// Most segments accepted for one representation (about 55 hours of
/// 1-second segments).
pub const MAX_SEGMENTS: usize = 200_000;
/// Most bytes of segment addresses in the whole manifest.
pub const MAX_URL_BYTES: usize = 64 * 1024 * 1024;
/// Most segments in the whole manifest (all representations together).
pub const MAX_TOTAL_SEGMENTS: usize = 1_000_000;
const TOO_MANY: &str = "too many segments";

pub fn parse_duration(s: &str) -> Option<f64> {
    let s = s.trim().strip_prefix('P')?;
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let mut total = 0.0;
    let mut num = String::new();
    for c in date.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let v: f64 = num.parse().ok()?;
            num.clear();
            total += v * match c {
                'Y' => 365.0 * 86400.0,
                'M' => 30.0 * 86400.0,
                'W' => 7.0 * 86400.0,
                'D' => 86400.0,
                _ => return None,
            };
        }
    }
    for c in time.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let v: f64 = num.parse().ok()?;
            num.clear();
            total += v * match c {
                'H' => 3600.0,
                'M' => 60.0,
                'S' => 1.0,
                _ => return None,
            };
        }
    }
    Some(total)
}

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn children<'a>(n: Node<'a, 'a>, name: &'a str) -> impl Iterator<Item = Node<'a, 'a>> + 'a {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn base_url(n: Node, parent: &str) -> String {
    match child(n, "BaseURL").and_then(|b| b.text()) {
        Some(t) => resolve(parent, t.trim()),
        None => parent.to_owned(),
    }
}

fn parse_range(r: Option<&str>) -> Option<ByteRange> {
    let (a, b) = r?.split_once('-')?;
    let (a, b): (u64, u64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    let length = b.checked_sub(a)?.checked_add(1)?;
    Some(ByteRange { offset: a, length })
}

/// Replace `$RepresentationID$`, `$Bandwidth$`, `$Number$`, `$Time$`
/// (with optional `%0Nd` width) in a SegmentTemplate string.
pub fn fill_template(t: &str, rep_id: &str, bandwidth: u64, number: u64, time: u64) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(start) = rest.find('$') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('$') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        if token.is_empty() {
            out.push('$');
        } else {
            let (name, fmt) = token
                .split_once('%')
                .map(|(n, f)| (n, Some(f)))
                .unwrap_or((token, None));
            let width = fmt
                .and_then(|f| {
                    f.strip_prefix('0')?
                        .strip_suffix('d')?
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(0)
                // u64 has at most 20 digits; more padding is never meaningful.
                .min(32);
            let value = match name {
                "RepresentationID" => Some(rep_id.to_owned()),
                "Bandwidth" => Some(bandwidth.to_string()),
                "Number" => Some(format!("{number:0width$}")),
                "Time" => Some(format!("{time:0width$}")),
                _ => None,
            };
            match value {
                Some(v) => out.push_str(&v),
                None => {
                    out.push('$');
                    out.push_str(token);
                    out.push('$');
                }
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

struct Template {
    media: Option<String>,
    init: Option<String>,
    start_number: u64,
    timescale: u64,
    duration: Option<u64>,
    /// (t, d, r) entries.
    timeline: Vec<(Option<u64>, u64, i64)>,
}

fn template_of(n: Node, inherited: Option<Template>) -> Option<Template> {
    let t = child(n, "SegmentTemplate");
    if t.is_none() {
        return inherited;
    }
    let t = t?;
    let mut tpl = inherited.unwrap_or(Template {
        media: None,
        init: None,
        start_number: 1,
        timescale: 1,
        duration: None,
        timeline: Vec::new(),
    });
    if let Some(v) = t.attribute("media") {
        tpl.media = Some(v.to_owned());
    }
    if let Some(v) = t.attribute("initialization") {
        tpl.init = Some(v.to_owned());
    }
    if let Some(v) = t.attribute("startNumber").and_then(|v| v.parse().ok()) {
        tpl.start_number = v;
    }
    if let Some(v) = t.attribute("timescale").and_then(|v| v.parse().ok()) {
        tpl.timescale = v;
    }
    if let Some(v) = t.attribute("duration").and_then(|v| v.parse().ok()) {
        tpl.duration = Some(v);
    }
    if let Some(tl) = child(t, "SegmentTimeline") {
        tpl.timeline = children(tl, "S")
            .map(|s| {
                (
                    s.attribute("t").and_then(|v| v.parse().ok()),
                    s.attribute("d").and_then(|v| v.parse().ok()).unwrap_or(0),
                    s.attribute("r").and_then(|v| v.parse().ok()).unwrap_or(0),
                )
            })
            .collect();
    }
    Some(tpl)
}

fn expand_template(
    tpl: &Template,
    base: &str,
    rep_id: &str,
    bw: u64,
    period_secs: Option<f64>,
    budget: &mut usize,
) -> Result<(Option<SegmentRef>, Vec<SegmentRef>), String> {
    let mut push = |segs: &mut Vec<SegmentRef>, url: String| -> Result<(), String> {
        *budget = budget
            .checked_sub(url.len() + 64)
            .ok_or("the manifest describes too much data")?;
        segs.push(SegmentRef::plain(url));
        Ok(())
    };
    let init = tpl
        .init
        .as_ref()
        .map(|i| SegmentRef::plain(resolve(base, &fill_template(i, rep_id, bw, 0, 0))));
    let media = tpl
        .media
        .as_ref()
        .ok_or("SegmentTemplate without media attribute")?;
    let mut segs = Vec::new();
    let mut number = tpl.start_number;
    if !tpl.timeline.is_empty() {
        let mut time = 0u64;
        for (i, (t, d, r)) in tpl.timeline.iter().enumerate() {
            if let Some(t) = t {
                time = *t;
            }
            let repeats: u64 = if *r < 0 {
                // Repeat until the next S@t or the end of the period.
                let next = tpl.timeline.get(i + 1).and_then(|n| n.0);
                let end = next
                    .or_else(|| period_secs.map(|p| (p * tpl.timescale as f64) as u64))
                    .ok_or("open-ended SegmentTimeline")?;
                ((end.saturating_sub(time)) / d.max(&1)).saturating_sub(1)
            } else {
                *r as u64
            };
            // Checked before allocating: a hostile manifest could ask for
            // billions of segments.
            if repeats >= (MAX_SEGMENTS - segs.len()) as u64 {
                return Err(TOO_MANY.into());
            }
            for _ in 0..=repeats {
                push(
                    &mut segs,
                    resolve(base, &fill_template(media, rep_id, bw, number, time)),
                )?;
                time = time.saturating_add(*d);
                number = number.saturating_add(1);
            }
        }
    } else {
        let d = tpl
            .duration
            .ok_or("SegmentTemplate without duration or timeline")?;
        let secs = period_secs.ok_or("unknown presentation duration")?;
        let count = ((secs * tpl.timescale as f64) / d as f64).ceil() as u64;
        if count > MAX_SEGMENTS as u64 {
            return Err(TOO_MANY.into());
        }
        for k in 0..count {
            push(
                &mut segs,
                resolve(
                    base,
                    &fill_template(
                        media,
                        rep_id,
                        bw,
                        number.saturating_add(k),
                        k.saturating_mul(d),
                    ),
                ),
            )?;
        }
    }
    Ok((init, segs))
}

pub fn parse(text: &str, manifest_url: &str) -> Result<Mpd, String> {
    let doc = Document::parse(text).map_err(|e| format!("invalid MPD: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "MPD" {
        return Err("not a DASH manifest".into());
    }
    let mut mpd = Mpd {
        duration: root
            .attribute("mediaPresentationDuration")
            .and_then(parse_duration),
        live: root.attribute("type") == Some("dynamic"),
        drm: root
            .descendants()
            .any(|n| n.is_element() && n.tag_name().name() == "ContentProtection"),
        representations: Vec::new(),
    };
    let base0 = base_url(root, manifest_url);
    let Some(period) = children(root, "Period").next() else {
        return Ok(mpd);
    };
    let period_secs = period
        .attribute("duration")
        .and_then(parse_duration)
        .or(mpd.duration);
    let base1 = base_url(period, &base0);
    let ptpl = template_of(period, None);
    let mut total = 0usize;
    let mut budget = MAX_URL_BYTES;
    for set in children(period, "AdaptationSet") {
        let base2 = base_url(set, &base1);
        let set_mime = set.attribute("mimeType").map(str::to_owned);
        let kind_of = |mime: Option<&str>, ct: Option<&str>| match ct
            .or(mime.and_then(|m| m.split('/').next()))
        {
            Some("video") => ContentKind::Video,
            Some("audio") => ContentKind::Audio,
            Some("text") | Some("application")
                if mime.is_some_and(|m| m.contains("vtt") || m.contains("ttml"))
                    || ct == Some("text") =>
            {
                ContentKind::Text
            }
            _ => ContentKind::Other,
        };
        let stpl_owned = template_of(set, ptpl.as_ref().map(clone_tpl));
        for rep in children(set, "Representation") {
            let id = rep.attribute("id").unwrap_or("").to_owned();
            let bw: u64 = rep
                .attribute("bandwidth")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let mime = rep
                .attribute("mimeType")
                .map(str::to_owned)
                .or(set_mime.clone());
            let kind = kind_of(mime.as_deref(), set.attribute("contentType"));
            let base3 = base_url(rep, &base2);
            let (init, segments) =
                if let Some(tpl) = template_of(rep, stpl_owned.as_ref().map(clone_tpl)) {
                    expand_template(&tpl, &base3, &id, bw, period_secs, &mut budget)?
                } else if let Some(list) =
                    child(rep, "SegmentList").or_else(|| child(set, "SegmentList"))
                {
                    let init = child(list, "Initialization").map(|i| SegmentRef {
                        url: i
                            .attribute("sourceURL")
                            .map(|u| resolve(&base3, u))
                            .unwrap_or_else(|| base3.clone()),
                        range: parse_range(i.attribute("range")),
                        key: None,
                        seq: 0,
                    });
                    let segs = children(list, "SegmentURL")
                        .map(|s| SegmentRef {
                            url: s
                                .attribute("media")
                                .map(|u| resolve(&base3, u))
                                .unwrap_or_else(|| base3.clone()),
                            range: parse_range(s.attribute("mediaRange")),
                            key: None,
                            seq: 0,
                        })
                        .collect();
                    (init, segs)
                } else {
                    // SegmentBase or bare BaseURL: one file.
                    (None, vec![SegmentRef::plain(base3.clone())])
                };
            total += segments.len();
            if total > MAX_TOTAL_SEGMENTS {
                return Err(TOO_MANY.into());
            }
            mpd.representations.push(Representation {
                id,
                kind,
                bandwidth: bw,
                width: rep
                    .attribute("width")
                    .or(set.attribute("width"))
                    .and_then(|v| v.parse().ok()),
                height: rep
                    .attribute("height")
                    .or(set.attribute("height"))
                    .and_then(|v| v.parse().ok()),
                codecs: rep
                    .attribute("codecs")
                    .or(set.attribute("codecs"))
                    .map(str::to_owned),
                mime,
                language: set.attribute("lang").map(str::to_owned),
                init,
                segments,
            });
        }
    }
    Ok(mpd)
}

fn clone_tpl(t: &Template) -> Template {
    Template {
        media: t.media.clone(),
        init: t.init.clone(),
        start_number: t.start_number,
        timescale: t.timescale,
        duration: t.duration,
        timeline: t.timeline.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_duration("PT0.5S"), Some(0.5));
        assert_eq!(parse_duration("P1DT1S"), Some(86401.0));
        assert_eq!(parse_duration("1H"), None);
    }

    #[test]
    fn templates() {
        assert_eq!(
            fill_template("$RepresentationID$/seg-$Number%05d$.m4s", "v1", 0, 42, 0),
            "v1/seg-00042.m4s"
        );
        assert_eq!(
            fill_template("t$Time$-b$Bandwidth$.m4s", "x", 800, 0, 90000),
            "t90000-b800.m4s"
        );
        assert_eq!(fill_template("cost$$5", "x", 0, 0, 0), "cost$5");
        assert_eq!(fill_template("$Unknown$", "x", 0, 0, 0), "$Unknown$");
    }

    const MPD: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT20S">
  <BaseURL>https://cdn.test/movie/</BaseURL>
  <Period>
    <AdaptationSet mimeType="video/mp4" codecs="avc1.640028">
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1"
          initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Number$.m4s"/>
      <Representation id="720p" bandwidth="3000000" width="1280" height="720"/>
      <Representation id="1080p" bandwidth="6000000" width="1920" height="1080"/>
    </AdaptationSet>
    <AdaptationSet mimeType="audio/mp4" lang="en">
      <Representation id="aud" bandwidth="128000" codecs="mp4a.40.2">
        <SegmentTemplate timescale="48000" initialization="a/init.mp4" media="a/t$Time$.m4s">
          <SegmentTimeline><S t="0" d="96000" r="3"/><S d="48000"/></SegmentTimeline>
        </SegmentTemplate>
      </Representation>
    </AdaptationSet>
    <AdaptationSet contentType="text" mimeType="text/vtt" lang="fr">
      <Representation id="subs-fr" bandwidth="1"><BaseURL>subs/fr.vtt</BaseURL></Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn segment_template_timeline_and_single_file() {
        let m = parse(MPD, "https://origin.test/manifest.mpd").unwrap();
        assert!(!m.live && !m.drm);
        assert_eq!(m.duration, Some(20.0));
        assert_eq!(m.representations.len(), 4);
        let v = &m.representations[1];
        assert_eq!(
            (v.id.as_str(), v.kind, v.height),
            ("1080p", ContentKind::Video, Some(1080))
        );
        assert_eq!(
            v.init.as_ref().unwrap().url,
            "https://cdn.test/movie/1080p/init.mp4"
        );
        assert_eq!(v.segments.len(), 5, "20 s / 4 s");
        assert_eq!(v.segments[4].url, "https://cdn.test/movie/1080p/5.m4s");
        let a = &m.representations[2];
        assert_eq!(a.kind, ContentKind::Audio);
        assert_eq!(a.language.as_deref(), Some("en"));
        assert_eq!(a.segments.len(), 5, "r=3 → 4 + 1");
        assert_eq!(a.segments[1].url, "https://cdn.test/movie/a/t96000.m4s");
        assert_eq!(a.segments[4].url, "https://cdn.test/movie/a/t384000.m4s");
        let s = &m.representations[3];
        assert_eq!(s.kind, ContentKind::Text);
        assert_eq!(s.segments[0].url, "https://cdn.test/movie/subs/fr.vtt");
    }

    #[test]
    fn segment_list_drm_and_live() {
        let list = r#"<MPD mediaPresentationDuration="PT8S"><Period><AdaptationSet mimeType="video/mp4">
          <Representation id="v" bandwidth="1"><BaseURL>file.mp4</BaseURL>
            <SegmentList><Initialization range="0-999"/><SegmentURL mediaRange="1000-4999"/><SegmentURL mediaRange="5000-8999"/></SegmentList>
          </Representation></AdaptationSet></Period></MPD>"#;
        let m = parse(list, "https://h.test/d/x.mpd").unwrap();
        let r = &m.representations[0];
        assert_eq!(
            r.init.as_ref().unwrap().range,
            Some(ByteRange {
                offset: 0,
                length: 1000
            })
        );
        assert_eq!(
            r.segments[1].range,
            Some(ByteRange {
                offset: 5000,
                length: 4000
            })
        );
        assert_eq!(r.segments[1].url, "https://h.test/d/file.mp4");

        let drm = r#"<MPD type="dynamic"><Period><AdaptationSet mimeType="video/mp4">
          <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
          <Representation id="v" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
        let m = parse(drm, "https://h.test/x.mpd").unwrap();
        assert!(m.drm && m.live);
        assert!(parse("<html/>", "https://h.test/").is_err());
        assert!(parse("not xml", "https://h.test/").is_err());
    }
}
