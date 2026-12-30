//! Marca los compases cuya duración no cuadra con la métrica.

use crate::model::*;

/// Arregla lo que homr interpreta mal aunque lea bien los símbolos.
///
/// Un silencio solo en su pentagrama llena el compás, diga lo que diga su figura. Si la
/// hoja no trae métrica escrita (`infer`), se toma la duración más común de los compases.
pub fn normalize(page: &mut Page, infer: bool) {
    let mut count = std::collections::HashMap::new();
    for n in &page.notes {
        *count.entry((n.measure, n.part, n.staff)).or_insert(0) += 1;
    }
    for n in &mut page.notes {
        if n.pitch.is_none() && count[&(n.measure, n.part, n.staff)] == 1 {
            n.whole_measure = true;
            n.onset = 0;
        }
    }
    if infer {
        infer_time(page);
    }
    for n in page.notes.iter_mut().filter(|n| n.whole_measure) {
        n.dur = page.measures[n.measure].nominal();
    }
}

fn infer_time(page: &mut Page) {
    let Some((beats, beat_type)) = page.measures.first().map(|m| (m.beats, m.beat_type)) else { return };
    let run = page.measures.iter().take_while(|m| (m.beats, m.beat_type) == (beats, beat_type)).count();
    let mut votes: std::collections::BTreeMap<i64, usize> = Default::default();
    let mut total = 0;
    for m in 0..run {
        for end in (0..page.parts.len()).flat_map(|p| staff_ends(page, m, p)) {
            *votes.entry(end).or_default() += 1;
            total += 1;
        }
    }
    let Some((&len, &most)) = votes.iter().max_by_key(|(_, n)| **n) else { return };
    let nominal = page.measures[0].nominal();
    if len == nominal || most * 2 < total {
        return;
    }
    let time = if len % TPQ == 0 { (len / TPQ, 4) } else { (len * 2 / TPQ, 8) };
    if len * 2 % TPQ == 0 && (1..=24).contains(&time.0) {
        for m in &mut page.measures[..run] {
            (m.beats, m.beat_type) = (time.0 as u8, time.1);
        }
    }
}

/// Lo que dura lo escrito en cada pentagrama con notas de una parte.
fn staff_ends(page: &Page, measure: usize, part: usize) -> Vec<i64> {
    (0..page.parts[part].staves.max(1))
        .filter_map(|staff| {
            page.notes
                .iter()
                .filter(|n| n.measure == measure && n.part == part && n.staff == staff && !n.whole_measure)
                .map(|n| n.onset + n.dur)
                .max()
        })
        .collect()
}

/// Duración real de un compás para la parte elegida.
pub fn content_len(page: &Page, measure: usize, part: usize) -> i64 {
    let nominal = page.measures[measure].nominal();
    let own = staff_ends(page, measure, part).into_iter().max().unwrap_or(0);
    if own > 0 {
        return own;
    }
    // Compás en silencio: dura lo mismo que en las otras partes, si son más cortas.
    let others = (0..page.parts.len()).flat_map(|p| staff_ends(page, measure, p)).max().unwrap_or(nominal);
    if others > 0 { others.min(nominal) } else { nominal }
}

/// Un valor por compás: `true` si hay que revisarlo.
pub fn suspicious(page: &Page, part: usize, first_page: bool) -> Vec<bool> {
    if part >= page.parts.len() {
        return vec![false; page.measures.len()];
    }
    let count = page.measures.len();
    // (duración, todos los pentagramas coinciden)
    let lens: Vec<(i64, bool)> = (0..count)
        .map(|m| {
            let ends = staff_ends(page, m, part);
            let longest = ends.iter().copied().max().unwrap_or(page.measures[m].nominal());
            (longest, ends.iter().all(|e| *e == longest))
        })
        .collect();
    let mut bad: Vec<bool> =
        (0..count).map(|m| lens[m].0 != page.measures[m].nominal() || !lens[m].1).collect();

    // Compás partido entre dos renglones o por una barra de repetición.
    let mut m = 0;
    while m + 1 < count {
        let nominal = page.measures[m].nominal();
        let split = page.measures[m].system != page.measures[m + 1].system
            || page.measures[m].repeat_end
            || page.measures[m + 1].repeat_start;
        if bad[m] && bad[m + 1] && split && lens[m].1 && lens[m + 1].1 && lens[m].0 + lens[m + 1].0 == nominal {
            bad[m] = false;
            bad[m + 1] = false;
            m += 1;
        }
        m += 1;
    }
    // Anacrusa al inicio y su complemento al final.
    if first_page && count > 1 && lens[0].1 && lens[0].0 < page.measures[0].nominal() {
        bad[0] = false;
        let last = count - 1;
        if lens[last].1 && lens[last].0 + lens[0].0 == page.measures[last].nominal() {
            bad[last] = false;
        }
    }
    // La duración cuadra, pero el lector vio una nota donde quedó un silencio.
    for n in page.notes.iter().filter(|n| n.part == part && n.doubtful && n.pitch.is_none()) {
        if let Some(flag) = bad.get_mut(n.measure) {
            *flag = true;
        }
    }
    for (flag, measure) in bad.iter_mut().zip(&page.measures) {
        *flag &= !measure.reviewed;
    }
    bad
}
