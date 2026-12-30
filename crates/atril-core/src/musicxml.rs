//! Convierte el MusicXML de homr (con sus comentarios `imgpos`) a una página de Atril.

use crate::model::*;
use roxmltree::{Document, Node};
use std::collections::HashMap;

fn text<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).map(str::trim)
}

fn number<T: std::str::FromStr>(node: Node, tag: &str) -> Option<T> {
    text(node, tag)?.parse().ok()
}

fn has(node: Node, tag: &str) -> bool {
    node.descendants().any(|c| c.has_tag_name(tag))
}

fn figure(name: &str) -> u8 {
    match name {
        "whole" | "breve" | "long" => 0,
        "half" => 1,
        "quarter" => 2,
        "eighth" => 3,
        "16th" => 4,
        "32nd" => 5,
        "64th" => 6,
        _ => 7,
    }
}

fn dynamics(node: Node) -> Option<u8> {
    let mark = node.descendants().find(|c| c.has_tag_name("dynamics"))?.first_element_child()?;
    Some(match mark.tag_name().name() {
        "ppp" | "pp" => 45,
        "p" => 58,
        "mp" => 70,
        "mf" => 82,
        "f" => 96,
        "ff" => 110,
        "fff" => 120,
        _ => return None,
    })
}

pub fn parse(xml: &str) -> Result<Page, String> {
    let doc = Document::parse(xml).map_err(|e| e.to_string())?;
    let mut page = Page::default();

    for (part, node) in doc.root_element().children().filter(|n| n.has_tag_name("part")).enumerate() {
        let (mut division, mut beats, mut beat_type, mut fifths) = (1i64, 4u8, 4u8, 0i8);
        let mut system = 0;
        let mut staves = 1u8;
        let mut velocity = 82u8;
        let mut ending: Vec<u8> = Vec::new();
        let mut open_slurs = 0i32;
        let mut clef_octaves: HashMap<u8, i8> = HashMap::new();

        for (index, measure) in node.children().filter(|n| n.has_tag_name("measure")).enumerate() {
            let mut position = 0i64;
            let mut last_onset = 0i64;
            let mut info = Measure::default();
            let mut ending_stops = false;

            for item in measure.children().filter(|n| n.is_element()) {
                match item.tag_name().name() {
                    "print" if item.attribute("new-system") == Some("yes") && index > 0 => system += 1,
                    "attributes" => {
                        division = number(item, "divisions").unwrap_or(division).max(1);
                        staves = number(item, "staves").unwrap_or(staves);
                        if let Some(time) = item.children().find(|c| c.has_tag_name("time")) {
                            beats = number(time, "beats").unwrap_or(beats);
                            beat_type = number(time, "beat-type").unwrap_or(beat_type);
                        }
                        if let Some(key) = item.children().find(|c| c.has_tag_name("key")) {
                            fifths = number(key, "fifths").unwrap_or(fifths);
                        }
                        for clef in item.children().filter(|c| c.has_tag_name("clef")) {
                            let staff = clef
                                .attribute("number")
                                .and_then(|v| v.trim().parse::<u8>().ok())
                                .unwrap_or(1)
                                .saturating_sub(1);
                            clef_octaves.insert(staff, number::<i8>(clef, "clef-octave-change").unwrap_or(0));
                        }
                    }
                    "backup" => position -= number::<i64>(item, "duration").unwrap_or(0) * TPQ / division,
                    "forward" => position += number::<i64>(item, "duration").unwrap_or(0) * TPQ / division,
                    "direction" => velocity = dynamics(item).unwrap_or(velocity),
                    "barline" => {
                        for c in item.children().filter(|c| c.is_element()) {
                            match (c.tag_name().name(), c.attribute("direction"), c.attribute("type")) {
                                ("repeat", Some("forward"), _) => info.repeat_start = true,
                                ("repeat", Some("backward"), _) => info.repeat_end = true,
                                ("ending", _, Some("start")) => {
                                    ending = c
                                        .attribute("number")
                                        .unwrap_or("1")
                                        .split([',', ' '])
                                        .filter_map(|n| n.trim().parse().ok())
                                        .collect();
                                }
                                ("ending", _, Some(_)) => ending_stops = true,
                                _ => {}
                            }
                        }
                    }
                    "note" => {
                        let is_chord = item.children().any(|c| c.has_tag_name("chord"));
                        let grace = item.children().any(|c| c.has_tag_name("grace"));
                        let dur = number::<i64>(item, "duration").unwrap_or(0) * TPQ / division;
                        let onset = if is_chord { last_onset } else { position };
                        let pitch = item.children().find(|c| c.has_tag_name("pitch")).map(|p| Pitch {
                            step: match text(p, "step") {
                                Some("C") => 0,
                                Some("D") => 1,
                                Some("E") => 2,
                                Some("F") => 3,
                                Some("G") => 4,
                                Some("A") => 5,
                                _ => 6,
                            },
                            alter: number(p, "alter").unwrap_or(0),
                            octave: number(p, "octave").unwrap_or(4),
                        });
                        let (x, y) = item
                            .children()
                            .filter(|c| c.is_comment())
                            .filter_map(|c| c.text()?.trim().strip_prefix("imgpos:"))
                            .find_map(|t| {
                                let (x, y) = t.split_once(',')?;
                                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                            })
                            .unwrap_or((0.0, 0.0));
                        let mut slur_starts = 0;
                        let mut slur_stops = 0;
                        for s in item.descendants().filter(|c| c.has_tag_name("slur")) {
                            match s.attribute("type") {
                                Some("start") => slur_starts += 1,
                                Some("stop") => slur_stops += 1,
                                _ => {}
                            }
                        }
                        open_slurs = (open_slurs - slur_stops).max(0) + slur_starts;
                        let tie = |kind| {
                            item.children().any(|c| c.has_tag_name("tie") && c.attribute("type") == Some(kind))
                        };
                        let tuplet = item.children().find(|c| c.has_tag_name("time-modification")).and_then(|t| {
                            Some((number(t, "actual-notes")?, number(t, "normal-notes")?))
                        });
                        let staff = number::<u8>(item, "staff").unwrap_or(1).saturating_sub(1);
                        page.notes.push(Note {
                            id: page.next_id,
                            measure: index,
                            part,
                            staff,
                            voice: number(item, "voice").unwrap_or(1),
                            onset,
                            dur: if grace { 0 } else { dur },
                            figure: text(item, "type").map_or(2, figure),
                            dots: item.children().filter(|c| c.has_tag_name("dot")).count() as u8,
                            tuplet,
                            pitch,
                            silenced: None,
                            clef_octave: clef_octaves.get(&staff).copied().unwrap_or(0),
                            grace,
                            trill: has(item, "trill-mark"),
                            mordent: has(item, "mordent") || has(item, "inverted-mordent"),
                            tie_start: tie("start"),
                            tie_stop: tie("stop"),
                            untied: false,
                            staccato: has(item, "staccato") || has(item, "staccatissimo"),
                            tenuto: has(item, "tenuto"),
                            accent: has(item, "accent") || has(item, "strong-accent"),
                            slurred: open_slurs > 0,
                            fermata: has(item, "fermata"),
                            velocity,
                            doubtful: false,
                            whole_measure: item
                                .children()
                                .any(|c| c.has_tag_name("rest") && c.attribute("measure") == Some("yes")),
                            x,
                            y,
                        });
                        page.next_id += 1;
                        if !is_chord && !grace {
                            last_onset = position;
                            position += dur;
                        }
                    }
                    _ => {}
                }
            }

            info.system = system;
            info.beats = beats;
            info.beat_type = beat_type;
            info.fifths = fifths;
            info.endings = ending.clone();
            if ending_stops {
                ending.clear();
            }
            match page.measures.get_mut(index) {
                None => page.measures.push(info),
                Some(known) => {
                    known.repeat_start |= info.repeat_start;
                    known.repeat_end |= info.repeat_end;
                    if known.endings.is_empty() {
                        known.endings = info.endings;
                    }
                }
            }
        }
        page.parts.push(PartInfo { staves });
    }
    if page.measures.is_empty() {
        return Err("La página no tiene compases".into());
    }
    Ok(page)
}
