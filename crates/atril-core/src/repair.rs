//! Corrige errores frecuentes de duración del lector (homr).
//!
//! 1. Adornos leídos como notas normales: compás más largo de lo nominal con un
//!    tramo contiguo de figuras cortas cuyas cabezas son claramente más chicas.
//! 2. Doble puntillo leído como uno o ninguno: compás más corto de lo nominal
//!    donde un único grupo al pasar a 2 puntillos cuadra el compás y completa
//!    el doble de su figura base con las notas cortas que le siguen.

use crate::model::*;
use crate::snap::Geometry;
use std::collections::{BTreeMap, BTreeSet};

/// Máximo de grupos contiguos en un tramo de adornos.
const MAX_GRACE_SPAN: usize = 6;
/// Promedio máximo de área relativa para aceptar un tramo de 2 o más cabezas.
const SPAN_MAX_MEAN_RATIO: f32 = 0.72;
/// Tope individual para evitar que una cabeza normal entre al tramo.
const SPAN_MAX_ITEM_RATIO: f32 = 0.80;
/// Con una sola cabeza de evidencia se exige un contraste más fuerte.
const SINGLE_MAX_RATIO: f32 = 0.58;
/// Separación mínima entre el mejor tramo y el segundo para evitar ambigüedad.
const CLEAR_MARGIN: f32 = 0.15;
/// Mínimo de cabezas normales en el renglón antes de usar la mediana de la página.
const MIN_SYSTEM_SAMPLES: usize = 6;
/// Mínimo de cabezas de referencia para comparar áreas.
const MIN_REF_SAMPLES: usize = 2;

struct Group {
    onset: i64,
    dur: i64,
    notes: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Head {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    area: f32,
}

/// Aplica las reglas automáticas de duración sobre una página ya colocada.
pub fn repair(page: &mut Page, geometry: &Geometry) {
    if page.measures.is_empty() || page.notes.is_empty() {
        return;
    }

    let staffs: BTreeSet<(usize, usize, u8)> = page
        .notes
        .iter()
        .filter(|n| n.measure < page.measures.len())
        .map(|n| (n.measure, n.part, n.staff))
        .collect();

    // Regla 1: adornos leídos como notas normales (compás pasado de duración).
    let heads = valid_heads(geometry);
    if !heads.is_empty() {
        let head_size = head_match_radius(&heads);
        let matched = match_note_heads(page, &heads, head_size);
        for &(measure, part, staff) in &staffs {
            repair_graces(page, &heads, &matched, measure, part, staff);
        }
    }

    // Regla 2: doble puntillo leído como uno o ninguno (compás corto).
    let protected = protected_short_measures(page, &staffs);
    for &(measure, part, staff) in &staffs {
        if !protected.contains(&(measure, part, staff)) {
            repair_double_dot(page, measure, part, staff);
        }
    }
}

fn median(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f32::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 1 { values[mid] } else { (values[mid - 1] + values[mid]) / 2.0 })
}

fn valid_heads(geometry: &Geometry) -> Vec<Head> {
    geometry
        .heads
        .iter()
        .filter(|h| h.iter().all(|v| v.is_finite()) && h[2] > 0.0 && h[3] > 0.0)
        .map(|h| Head { x: h[0], y: h[1], w: h[2], h: h[3], area: h[2] * h[3] })
        .collect()
}

fn head_match_radius(heads: &[Head]) -> f32 {
    let mut ws: Vec<f32> = heads.iter().map(|h| h.w).collect();
    let mut hs: Vec<f32> = heads.iter().map(|h| h.h).collect();
    let w = median(&mut ws).unwrap_or(0.0);
    let h = median(&mut hs).unwrap_or(0.0);
    w.max(h).max(4.0)
}

/// Empareja cada nota con altura a la cabeza detectada más cercana dentro de una cabeza de distancia.
fn match_note_heads(page: &Page, heads: &[Head], radius: f32) -> Vec<Option<usize>> {
    page.notes
        .iter()
        .map(|n| {
            if n.pitch.is_none() || !n.x.is_finite() || !n.y.is_finite() {
                return None;
            }
            let (best_idx, best_dist) = heads
                .iter()
                .enumerate()
                .map(|(i, h)| (i, (h.x - n.x).hypot(h.y - n.y)))
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            (best_dist < radius).then_some(best_idx)
        })
        .collect()
}

/// Índices de las notas de un pentagrama si cumple las condiciones básicas para repararse.
fn single_voice_staff(page: &Page, measure: usize, part: usize, staff: u8) -> Option<Vec<usize>> {
    let m = page.measures.get(measure)?;
    if m.reviewed || m.nominal() <= 0 {
        return None;
    }
    let indices: Vec<usize> = page
        .notes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.measure == measure && n.part == part && n.staff == staff)
        .map(|(i, _)| i)
        .collect();
    if indices.is_empty() {
        return None;
    }
    let voice = page.notes[indices[0]].voice;
    for &i in &indices {
        let n = &page.notes[i];
        if n.whole_measure || n.voice != voice || n.onset < 0 || n.dur < 0 {
            return None;
        }
    }
    Some(indices)
}

fn staff_end(page: &Page, indices: &[usize]) -> Option<i64> {
    let mut end = 0i64;
    for &i in indices {
        let n = &page.notes[i];
        end = end.max(n.onset.checked_add(n.dur)?);
    }
    Some(end)
}

fn non_grace_end(page: &Page, indices: &[usize]) -> Option<i64> {
    let mut found = false;
    let mut end = 0i64;
    for &i in indices {
        let n = &page.notes[i];
        if !n.grace {
            found = true;
            end = end.max(n.onset.checked_add(n.dur)?);
        }
    }
    found.then_some(end)
}

/// Agrupa las notas no-adorno del pentagrama por su onset, en orden cronológico.
fn non_grace_groups(page: &Page, indices: &[usize]) -> Vec<Group> {
    let mut by_onset: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for &i in indices {
        let n = &page.notes[i];
        if !n.grace {
            by_onset.entry(n.onset).or_default().push(i);
        }
    }
    by_onset
        .into_iter()
        .map(|(onset, notes)| {
            let dur = notes.iter().map(|&i| page.notes[i].dur).max().unwrap_or(0);
            Group { onset, dur, notes }
        })
        .collect()
}

fn uniform_dur(page: &Page, group: &Group) -> Option<i64> {
    let first = page.notes[*group.notes.first()?].dur;
    if first <= 0 {
        return None;
    }
    group.notes.iter().all(|&i| page.notes[i].dur == first).then_some(first)
}

/// Mediana del área de cabezas normales en el renglón (o en el mismo pentagrama de la página).
fn reference_area(
    page: &Page,
    heads: &[Head],
    matched: &[Option<usize>],
    system: usize,
    part: usize,
    staff: u8,
    excluded_notes: &[usize],
) -> Option<f32> {
    let mut sys_areas = Vec::new();
    let mut page_areas = Vec::new();
    for (idx, n) in page.notes.iter().enumerate() {
        if n.grace || n.part != part || n.staff != staff || n.measure >= page.measures.len() {
            continue;
        }
        if excluded_notes.contains(&idx) {
            continue;
        }
        let Some(head_idx) = matched[idx] else { continue };
        let area = heads[head_idx].area;
        page_areas.push(area);
        if page.measures[n.measure].system == system {
            sys_areas.push(area);
        }
    }
    if sys_areas.len() >= MIN_SYSTEM_SAMPLES {
        return median(&mut sys_areas).filter(|&a| a > 0.0);
    }
    if page_areas.len() >= MIN_REF_SAMPLES {
        return median(&mut page_areas).filter(|&a| a > 0.0);
    }
    // Último recurso si casi no hay notas emparejadas: usar cabezas de la página fuera del tramo.
    let excluded_heads: Vec<usize> = excluded_notes.iter().filter_map(|&idx| matched[idx]).collect();
    let mut other_heads: Vec<f32> = heads
        .iter()
        .enumerate()
        .filter(|(i, _)| !excluded_heads.contains(i))
        .map(|(_, h)| h.area)
        .collect();
    if other_heads.len() >= MIN_REF_SAMPLES {
        return median(&mut other_heads).filter(|&a| a > 0.0);
    }
    None
}

fn is_grace_candidate_group(page: &Page, group: &Group) -> bool {
    let Some(dur) = uniform_dur(page, group) else { return false };
    if dur > TPQ / 4 {
        return false;
    }
    group.notes.iter().all(|&i| {
        let n = &page.notes[i];
        n.pitch.is_some() && n.figure >= 4 && n.dots == 0 && n.tuplet.is_none()
    })
}

/// Grupos seguidos de la misma figura que contienen el tramo.
fn same_figure_run(page: &Page, groups: &[Group], start: usize, end: usize) -> (usize, usize) {
    let joined = |a: usize, b: usize| {
        let (x, y) = (&page.notes[groups[a].notes[0]], &page.notes[groups[b].notes[0]]);
        x.figure == y.figure && y.pitch.is_some() && x.pitch.is_some() && groups[a].onset + groups[a].dur == groups[b].onset
    };
    let (mut first, mut last) = (start, end);
    while first > 0 && joined(first - 1, first) {
        first -= 1;
    }
    while last < groups.len() && joined(last - 1, last) {
        last += 1;
    }
    (first, last)
}

/// Tresillos sin el 3 impreso: también sobran, un tercio de lo escrito. En Brahms hay muchos.
fn may_be_tuplets(page: &Page, groups: &[Group], start: usize, end: usize, excess: i64) -> bool {
    let (first, last) = same_figure_run(page, groups, start, end);
    let written: i64 = groups[first..last].iter().map(|g| g.dur).sum();
    written >= excess.saturating_mul(3)
}

/// Un adorno se distingue de las notas de su misma figura que tiene al lado.
fn neighbors_are_bigger(
    page: &Page,
    heads: &[Head],
    matched: &[Option<usize>],
    groups: &[Group],
    start: usize,
    end: usize,
    biggest: f32,
) -> bool {
    let (first, last) = same_figure_run(page, groups, start, end);
    let beside = (start > first).then(|| start - 1).into_iter().chain((end < last).then_some(end));
    beside.flat_map(|g| &groups[g].notes).filter_map(|&i| matched[i]).all(|h| biggest <= heads[h].area * SPAN_MAX_ITEM_RATIO)
}

fn repair_graces(
    page: &mut Page,
    heads: &[Head],
    matched: &[Option<usize>],
    measure: usize,
    part: usize,
    staff: u8,
) {
    let Some(indices) = single_voice_staff(page, measure, part, staff) else { return };
    let nominal = page.measures[measure].nominal();
    let Some(len) = staff_end(page, &indices) else { return };
    if len <= nominal {
        return;
    }
    let excess = len - nominal;
    let groups = non_grace_groups(page, &indices);
    if groups.is_empty() {
        return;
    }

    let system = page.measures[measure].system;
    // (start_group, end_group, mean_ratio)
    let mut candidates: Vec<(usize, usize, f32)> = Vec::new();

    for start in 0..groups.len() {
        if !is_grace_candidate_group(page, &groups[start]) {
            continue;
        }
        let mut sum = 0i64;
        let max_end = (start + MAX_GRACE_SPAN).min(groups.len());
        for end in (start + 1)..=max_end {
            let cur = &groups[end - 1];
            if end > start + 1 {
                if !is_grace_candidate_group(page, cur) {
                    break;
                }
                let prev = &groups[end - 2];
                if prev.onset.checked_add(prev.dur) != Some(cur.onset) {
                    break;
                }
            }
            let Some(next_sum) = sum.checked_add(cur.dur) else { break };
            sum = next_sum;
            if sum > excess {
                break;
            }
            if sum < excess {
                continue;
            }

            let span_notes: Vec<usize> =
                groups[start..end].iter().flat_map(|g| g.notes.iter().copied()).collect();
            let Some(ref_area) =
                reference_area(page, heads, matched, system, part, staff, &span_notes)
            else {
                continue;
            };
            let ratios: Vec<f32> =
                span_notes.iter().filter_map(|&idx| matched[idx].map(|h| heads[h].area / ref_area)).collect();
            if ratios.is_empty() || ratios.len() * 2 < span_notes.len() {
                continue;
            }
            let mean = ratios.iter().sum::<f32>() / ratios.len() as f32;
            let max = ratios.iter().copied().fold(0.0f32, f32::max);
            if may_be_tuplets(page, &groups, start, end, excess)
                || !neighbors_are_bigger(page, heads, matched, &groups, start, end, max * ref_area)
            {
                continue;
            }
            let small_enough = if ratios.len() == 1 {
                mean <= SINGLE_MAX_RATIO
            } else {
                mean <= SPAN_MAX_MEAN_RATIO && max <= SPAN_MAX_ITEM_RATIO
            };
            if small_enough {
                candidates.push((start, end, mean));
            }
        }
    }

    if candidates.is_empty() {
        return;
    }
    candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
    if candidates.len() > 1 && candidates[1].2 - candidates[0].2 < CLEAR_MARGIN {
        return;
    }

    let (start, end, _) = candidates[0];
    let span_start = groups[start].onset;
    let Some(span_end) = groups[end - 1].onset.checked_add(groups[end - 1].dur) else { return };
    let target_onset = if end < groups.len() {
        let Some(next) = groups[end].onset.checked_sub(excess) else { return };
        next
    } else {
        nominal
    };
    if target_onset < 0 {
        return;
    }

    let span_set: Vec<usize> =
        groups[start..end].iter().flat_map(|g| g.notes.iter().copied()).collect();
    let backup: Vec<(usize, i64, i64, bool)> =
        indices.iter().map(|&i| (i, page.notes[i].onset, page.notes[i].dur, page.notes[i].grace)).collect();

    for &i in &indices {
        let n = &mut page.notes[i];
        if span_set.contains(&i) {
            n.grace = true;
            n.dur = 0;
            n.onset = target_onset;
        } else if n.onset >= span_end {
            n.onset -= excess;
        } else if n.grace && n.onset > span_start && n.onset < span_end {
            n.onset = target_onset;
        }
    }

    // Garantía: tras corregir, el pentagrama debe medir exactamente lo nominal.
    let valid = indices.iter().all(|&i| page.notes[i].onset >= 0)
        && non_grace_end(page, &indices) == Some(nominal)
        && staff_end(page, &indices) == Some(nominal);
    if !valid {
        for (i, onset, dur, grace) in backup {
            let n = &mut page.notes[i];
            (n.onset, n.dur, n.grace) = (onset, dur, grace);
        }
    }
}

/// Compases cortos válidos (anacrusas, repeticiones y compases partidos) que Regla 2 no debe tocar.
fn protected_short_measures(page: &Page, staffs: &BTreeSet<(usize, usize, u8)>) -> BTreeSet<(usize, usize, u8)> {
    let mut out = BTreeSet::new();
    let count = page.measures.len();
    if count == 0 {
        return out;
    }

    // Duración observada por (measure, part, staff) y por (measure, part).
    let mut staff_lens: BTreeMap<(usize, usize, u8), i64> = BTreeMap::new();
    let mut part_lens: BTreeMap<(usize, usize), i64> = BTreeMap::new();
    for n in &page.notes {
        if n.measure >= count || n.whole_measure || n.onset < 0 || n.dur < 0 {
            continue;
        }
        let Some(end) = n.onset.checked_add(n.dur) else { continue };
        staff_lens
            .entry((n.measure, n.part, n.staff))
            .and_modify(|e| *e = (*e).max(end))
            .or_insert(end);
        part_lens.entry((n.measure, n.part)).and_modify(|e| *e = (*e).max(end)).or_insert(end);
    }

    let is_split = |a: usize, b: usize| {
        page.measures[a].system != page.measures[b].system
            || page.measures[a].repeat_end
            || page.measures[b].repeat_start
    };

    for &(m, part, staff) in staffs {
        let meas = &page.measures[m];
        let nom = meas.nominal();
        // El primer compás de la página y los de barra de repetición no se tocan.
        if m == 0 || meas.repeat_start || meas.repeat_end {
            out.insert((m, part, staff));
            continue;
        }
        let s_len = staff_lens.get(&(m, part, staff)).copied().unwrap_or(nom);
        let p_len = part_lens.get(&(m, part)).copied().unwrap_or(nom);

        // Compás partido con el siguiente.
        if m + 1 < count && is_split(m, m + 1) && page.measures[m + 1].nominal() == nom {
            let next_s = staff_lens.get(&(m + 1, part, staff)).copied().unwrap_or(nom);
            let next_p = part_lens.get(&(m + 1, part)).copied().unwrap_or(nom);
            if (s_len < nom && next_s < nom && s_len + next_s == nom)
                || (p_len < nom && next_p < nom && p_len + next_p == nom)
            {
                out.insert((m, part, staff));
                continue;
            }
        }
        // Compás partido con el anterior.
        if m > 0 && is_split(m - 1, m) && page.measures[m - 1].nominal() == nom {
            let prev_s = staff_lens.get(&(m - 1, part, staff)).copied().unwrap_or(nom);
            let prev_p = part_lens.get(&(m - 1, part)).copied().unwrap_or(nom);
            if (prev_s < nom && s_len < nom && prev_s + s_len == nom)
                || (prev_p < nom && p_len < nom && prev_p + p_len == nom)
            {
                out.insert((m, part, staff));
                continue;
            }
        }
        // Último compás de la página que completa una anacrusa inicial.
        if m + 1 == count && count > 1 {
            let first_nom = page.measures[0].nominal();
            let first_s = staff_lens.get(&(0, part, staff)).copied().unwrap_or(first_nom);
            let first_p = part_lens.get(&(0, part)).copied().unwrap_or(first_nom);
            if (first_s < first_nom && first_s + s_len == nom) || (first_p < first_nom && first_p + p_len == nom) {
                out.insert((m, part, staff));
            }
        }
    }
    out
}

fn repair_double_dot(page: &mut Page, measure: usize, part: usize, staff: u8) {
    let Some(indices) = single_voice_staff(page, measure, part, staff) else { return };
    let nominal = page.measures[measure].nominal();
    let Some(len) = staff_end(page, &indices) else { return };
    if len >= nominal {
        return;
    }
    let deficit = nominal - len;
    let groups = non_grace_groups(page, &indices);
    if groups.len() < 2 {
        return;
    }

    let mut winner: Option<(usize, i64, bool)> = None;
    for (i, g) in groups.iter().enumerate() {
        let Some(cur_dur) = uniform_dur(page, g) else { continue };
        let first = &page.notes[g.notes[0]];
        let (fig, dots) = (first.figure, first.dots);
        if dots > 1 {
            continue;
        }
        if !g.notes.iter().all(|&idx| {
            let n = &page.notes[idx];
            n.pitch.is_some() && n.tuplet.is_none() && n.figure == fig && n.dots == dots
        }) {
            continue;
        }
        let base = figure_ticks(fig, 0, None);
        if base <= 0 || base % 4 != 0 || cur_dur != figure_ticks(fig, dots, None) {
            continue;
        }
        let new_dur = figure_ticks(fig, 2, None);
        if new_dur - cur_dur != deficit {
            continue;
        }

        // Las notas más cortas inmediatas deben sumar 1/4 de la figura base.
        let need = base / 4;
        let mut acc = 0i64;
        let Some(mut expected_onset) = g.onset.checked_add(cur_dur) else { continue };
        let mut j = i + 1;
        while j < groups.len() && acc < need {
            let next = &groups[j];
            if next.onset != expected_onset {
                break;
            }
            let Some(ndur) = uniform_dur(page, next) else { break };
            if ndur >= base || !next.notes.iter().all(|&idx| page.notes[idx].pitch.is_some()) {
                break;
            }
            let Some(sum) = acc.checked_add(ndur) else { break };
            if sum > need {
                break;
            }
            acc = sum;
            let Some(next_end) = expected_onset.checked_add(ndur) else { break };
            expected_onset = next_end;
            j += 1;
        }
        // Si las notas cortas siguen de largo no son el remate del puntillo.
        let goes_on = groups.get(j).is_some_and(|next| {
            let (a, b) = (&page.notes[groups[j - 1].notes[0]], &page.notes[next.notes[0]]);
            b.pitch.is_some() && b.figure >= a.figure
        });
        if acc == need {
            if winner.is_some() {
                return; // Más de un candidato: ambiguo, no tocar.
            }
            winner = Some((i, new_dur, goes_on));
        }
    }

    let Some((win_idx, new_dur, false)) = winner else { return };
    let win_group = &groups[win_idx];
    let Some(old_end) = win_group.onset.checked_add(win_group.dur) else { return };
    let backup: Vec<(usize, i64, i64, u8)> =
        indices.iter().map(|&i| (i, page.notes[i].onset, page.notes[i].dur, page.notes[i].dots)).collect();

    for &i in &indices {
        let n = &mut page.notes[i];
        if win_group.notes.contains(&i) {
            n.dots = 2;
            n.dur = new_dur;
        } else if n.onset >= old_end {
            n.onset += deficit;
        }
    }

    // Garantía: tras corregir, el pentagrama debe medir exactamente lo nominal.
    let valid = indices.iter().all(|&i| page.notes[i].onset >= 0)
        && non_grace_end(page, &indices) == Some(nominal)
        && staff_end(page, &indices) == Some(nominal);
    if !valid {
        for (i, onset, dur, dots) in backup {
            let n = &mut page.notes[i];
            (n.onset, n.dur, n.dots) = (onset, dur, dots);
        }
    }
}
