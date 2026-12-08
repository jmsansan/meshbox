//! `clip` (#33): keyframe clips of a model's pivoted parts.

use std::collections::HashMap;

use super::lex::{Node, Token};
use super::{Parsed, Parser, check_name, decimal, duplicate};
use crate::clip::{
    Clip, ClipNode, Ease, MAX_BAKED, MAX_KEYS, MAX_TICK, MAX_TRACKS, Property, Track,
};
use crate::document::{Document, Entry};
use crate::model::{PivotAt, find_pivot};
use crate::{Error, ErrorCode};

/// The largest turn, in degrees either way: a thousand turns.
const MAX_DEGREES: f64 = 360_000.0;
/// The largest offset, in units either way, and the largest scale.
const MAX_AMOUNT: f64 = 65536.0;
/// The most ticks a second.
const MAX_TICK_RATE: u64 = 1000;

/// A clip as written, before its parts are looked up.
pub(super) struct ClipDef<'a> {
    name: Token<'a>,
    model: Token<'a>,
    looping: bool,
    tick_rate: u32,
    tracks: Vec<TrackDef<'a>>,
}

/// A track line as written.
struct TrackDef<'a> {
    part: Token<'a>,
    property: Property,
    ease: Ease,
    keys: Vec<(u32, [f64; 3])>,
}

/// A decimal from `-max` to `max`, read in `f64`.
fn amount(token: Token, max: f64, what: &str) -> Parsed<f64> {
    let value = decimal(token.text).and_then(|_| token.text.parse::<f64>().ok());
    match value {
        Some(v) if v.abs() <= max => Ok(v),
        Some(_) => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("{what} is -{max} to {max}, not `{}`", token.text),
        )),
        None => Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a number such as `90` or `-0.5`, not `{}`",
                token.text
            ),
        )),
    }
}

/// A key's value: degrees for a turn, `x,y,z` for `move`, a number or `x,y,z` for
/// `scale`.
fn key_value(token: Token, property: Property) -> Parsed<[f64; 3]> {
    let parts: Vec<&str> = token.text.split(',').collect();
    let mut offset = 0;
    let mut values = Vec::with_capacity(3);
    for part in &parts {
        let t = Token {
            text: part,
            pos: token.at(offset),
        };
        offset += part.chars().count() + 1;
        let what = match property {
            Property::Move => "An offset in units",
            Property::Scale => "A scale",
            _ => "A turn in degrees",
        };
        let max = match property {
            Property::Move | Property::Scale => MAX_AMOUNT,
            _ => MAX_DEGREES,
        };
        values.push(amount(t, max, what)?);
    }
    match (property, values.as_slice()) {
        (Property::Move | Property::Scale, &[x, y, z]) => Ok([x, y, z]),
        (Property::Scale, &[s]) => Ok([s; 3]),
        (Property::Move, _) => Err(token.error(
            ErrorCode::Syntax,
            format!("Expected an offset such as `0,1,0`, not `{}`", token.text),
        )),
        (Property::Scale, _) => Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a scale such as `2` or `1,2,1`, not `{}`",
                token.text
            ),
        )),
        (_, &[d]) => Ok([d, 0.0, 0.0]),
        _ => Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a turn in degrees such as `90`, not `{}`",
                token.text
            ),
        )),
    }
}

/// `PART[/SUB] PROPERTY TICK:VALUE ... [ease=step|linear]`.
fn track_line<'a>(node: &Node<'a>) -> Parsed<TrackDef<'a>> {
    if let Some(child) = node.children.first() {
        return Err(child.line.first().error(
            ErrorCode::Syntax,
            "A track is one line, with nothing indented under it",
        ));
    }
    let tokens = &node.line.tokens;
    let part = tokens[0];
    for (i, piece) in part.text.split('/').enumerate() {
        let offset: usize = part
            .text
            .split('/')
            .take(i)
            .map(|p| p.chars().count() + 1)
            .sum();
        check_name(Token {
            text: piece,
            pos: part.at(offset),
        })?;
    }
    let word = *tokens.get(1).ok_or_else(|| {
        part.end_error(
            "Expected what the track animates: `rotate_x`, `rotate_y`, `rotate_z`, `move` or `scale`"
                .to_owned(),
        )
    })?;
    let property = Property::parse(word.text).ok_or_else(|| {
        word.error(
            ErrorCode::Syntax,
            format!(
                "Unknown property `{}`; expected `rotate_x`, `rotate_y`, `rotate_z`, `move` or `scale`",
                word.text
            ),
        )
    })?;
    let mut ease = None;
    let mut keys: Vec<(u32, [f64; 3])> = Vec::new();
    for &t in &tokens[2..] {
        if let Some(v) = t.text.strip_prefix("ease=") {
            if ease.is_some() {
                return Err(t.error(ErrorCode::Syntax, "Option `ease` is given twice"));
            }
            ease = Some(match v {
                "step" => Ease::Step,
                "linear" => Ease::Linear,
                _ => {
                    return Err(Error::at(
                        t.at(5),
                        ErrorCode::InvalidArgument,
                        format!("`ease=` is `step` or `linear`, not `{v}`"),
                    ));
                }
            });
            continue;
        }
        if ease.is_some() {
            return Err(t.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after `ease=`", t.text),
            ));
        }
        let Some((tick, value)) = t.text.split_once(':') else {
            return Err(t.error(
                ErrorCode::Syntax,
                format!(
                    "Expected a key `TICK:VALUE`, such as `12:90`, or `ease=`, not `{}`",
                    t.text
                ),
            ));
        };
        let tick_token = Token {
            text: tick,
            pos: t.pos,
        };
        let tick = super::tree::whole(tick_token, 0, u64::from(MAX_TICK), "A tick")? as u32;
        if let Some(&(last, _)) = keys.last() {
            if tick <= last {
                return Err(tick_token.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "Keys go in order of their ticks; tick {tick} must come after tick {last}"
                    ),
                ));
            }
        }
        let value = key_value(
            Token {
                text: value,
                pos: t.at(tick_token.text.chars().count() + 1),
            },
            property,
        )?;
        if keys.len() == MAX_KEYS {
            return Err(t.error(
                ErrorCode::LimitExceeded,
                format!("A track has at most {MAX_KEYS} keys"),
            ));
        }
        keys.push((tick, value));
    }
    if keys.is_empty() {
        return Err(word.end_error(
            "Expected keys `TICK:VALUE` after the property, such as `0:0 12:90`".to_owned(),
        ));
    }
    Ok(TrackDef {
        part,
        property,
        ease: ease.unwrap_or(Ease::Step),
        keys,
    })
}

impl<'a> Parser<'a, '_> {
    /// `clip NAME model=MODEL [loop|once] [tick_rate=60]` with track lines.
    pub(super) fn clip(&mut self, node: &Node<'a>) -> Parsed<()> {
        let tokens = &node.line.tokens;
        let name = *tokens
            .get(1)
            .ok_or_else(|| tokens[0].end_error("Expected a name for the clip".to_owned()))?;
        check_name(name)?;
        let (mut model, mut looping, mut tick_rate) = (None, None, None);
        for &t in &tokens[2..] {
            let (key, value) = match t.text.split_once('=') {
                Some((k, v)) => (
                    k,
                    Some(Token {
                        text: v,
                        pos: t.at(k.chars().count() + 1),
                    }),
                ),
                None => (t.text, None),
            };
            let twice = match (key, value) {
                ("loop" | "once", None) => looping.replace(key == "loop").is_some(),
                ("model", Some(v)) => {
                    check_name(v)?;
                    model.replace(v).is_some()
                }
                ("tick_rate", Some(v)) => {
                    let n = super::tree::whole(v, 1, MAX_TICK_RATE, "A tick rate")?;
                    tick_rate.replace(n as u32).is_some()
                }
                _ => {
                    return Err(t.error(
                        ErrorCode::Syntax,
                        format!(
                            "Unexpected `{}` in a clip's line; expected `model=`, `loop`, `once` or `tick_rate=`",
                            t.text
                        ),
                    ));
                }
            };
            if twice {
                return Err(t.error(
                    ErrorCode::Syntax,
                    if value.is_some() {
                        format!("Option `{key}` is given twice")
                    } else {
                        "A clip is `loop` or `once`, once".to_owned()
                    },
                ));
            }
        }
        let last = tokens[tokens.len() - 1];
        let model = model.ok_or_else(|| {
            last.end_error("Expected `model=MODEL`: the model the clip animates".to_owned())
        })?;
        let mut tracks: Vec<TrackDef<'a>> = Vec::new();
        for child in &node.children {
            if tracks.len() == MAX_TRACKS {
                self.errors.push(child.line.first().error(
                    ErrorCode::LimitExceeded,
                    format!("A clip has at most {MAX_TRACKS} tracks"),
                ));
                break;
            }
            match track_line(child) {
                Ok(t) => {
                    if let Some(first) = tracks
                        .iter()
                        .find(|o| o.part.text == t.part.text && o.property == t.property)
                    {
                        self.errors.push(Error::at(
                            child.line.tokens[1].pos,
                            ErrorCode::DuplicateName,
                            format!(
                                "`{} {}` is animated twice; first on line {}",
                                t.part.text,
                                t.property.name(),
                                first.part.pos.line
                            ),
                        ));
                    } else {
                        tracks.push(t);
                    }
                }
                Err(e) => self.errors.push(e),
            }
        }
        if node.children.is_empty() {
            return Err(name.error(
                ErrorCode::Syntax,
                "A clip needs tracks such as `lid rotate_x 0:0 12:-100`, indented under it",
            ));
        }
        self.clips.push(ClipDef {
            name,
            model,
            looping: looping.unwrap_or(false),
            tick_rate: tick_rate.unwrap_or(60),
            tracks,
        });
        Ok(())
    }

    /// Looks up each clip's model and parts. A name that a definition with errors had
    /// is passed over without a second error.
    pub(super) fn resolve_clips(&mut self, document: &Document) -> Vec<Clip> {
        let mut out = Vec::new();
        let mut first: HashMap<&str, crate::Position> = HashMap::new();
        let defined: Vec<&str> = self.order.iter().map(|&d| self.def_name(d).text).collect();
        let defs = std::mem::take(&mut self.clips);
        // The glTF keys of every clip together, so that a document's clips stay small.
        let mut left = MAX_BAKED as u64;
        for def in &defs {
            if let Some(&at) = first.get(def.name.text) {
                self.errors
                    .push(duplicate(def.name, "Clip", at, self.names));
                continue;
            }
            first.insert(def.name.text, def.name.pos);
            let entry = match document.find(def.model.text) {
                Ok(e @ Entry::Shapes(_)) => e,
                Ok(_) => {
                    self.errors.push(def.model.error(
                        ErrorCode::InvalidArgument,
                        format!(
                            "`{}` has no parts to animate; a clip animates the pivoted parts of a `model` of shapes",
                            def.model.text
                        ),
                    ));
                    continue;
                }
                Err(_) => {
                    if !defined.contains(&def.model.text) {
                        self.errors.push(def.model.error(
                            ErrorCode::UnknownName,
                            format!("Unknown model `{}`", def.model.text),
                        ));
                    }
                    continue;
                }
            };
            let mut nodes: Vec<ClipNode> = Vec::new();
            let mut tracks = Vec::new();
            let mut failed = false;
            for t in &def.tracks {
                let path = format!("{}/{}", def.model.text, t.part.text);
                let index = match nodes.iter().position(|n| n.name == path) {
                    Some(i) => i,
                    None => {
                        let names: Vec<&str> = t.part.text.split('/').collect();
                        let (rest, unit) = match find_pivot(document, entry, &names) {
                            PivotAt::Found { rest, unit } => (rest, unit),
                            PivotAt::Missing => {
                                self.errors.push(t.part.error(
                                    ErrorCode::UnknownName,
                                    format!(
                                        "Model `{}` has no part `{}` with a pivot; a clip animates parts with `pivot=`",
                                        def.model.text, t.part.text
                                    ),
                                ));
                                failed = true;
                                continue;
                            }
                            PivotAt::Ambiguous(i) => {
                                let offset: usize =
                                    names[..i].iter().map(|n| n.chars().count() + 1).sum();
                                self.errors.push(Error::at(
                                    t.part.at(offset),
                                    ErrorCode::InvalidArgument,
                                    format!(
                                        "More than one part is named `{}` there; name the parts a clip animates",
                                        names[i]
                                    ),
                                ));
                                failed = true;
                                continue;
                            }
                        };
                        nodes.push(ClipNode {
                            name: path,
                            rest,
                            unit,
                        });
                        nodes.len() - 1
                    }
                };
                tracks.push(Track {
                    node: index,
                    property: t.property,
                    ease: t.ease,
                    keys: t.keys.clone(),
                });
            }
            if failed {
                continue;
            }
            let clip = Clip {
                name: def.name.text.to_owned(),
                model: def.model.text.to_owned(),
                looping: def.looping,
                tick_rate: def.tick_rate,
                nodes,
                tracks,
            };
            if clip.too_fast() {
                self.errors.push(def.name.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "Clip `{}` turns a part faster than 90 degrees a tick; spread its keys further apart",
                        def.name.text
                    ),
                ));
                continue;
            }
            match left.checked_sub(clip.key_count()) {
                Some(l) => left = l,
                None => {
                    self.errors.push(def.name.error(
                        ErrorCode::LimitExceeded,
                        format!(
                            "The clips make more glTF keys together than the limit of {MAX_BAKED}, with clip `{}`",
                            def.name.text
                        ),
                    ));
                    continue;
                }
            }
            out.push(clip);
        }
        out
    }
}
