//! Acomoda las notas leídas sobre las cabezas de nota detectadas en la imagen.
//!
//! La posición que da homr es aproximada. Aquí se alinean, en orden, los grupos
//! de notas simultáneas con las columnas de cabezas de cada renglón.

use crate::model::*;
use serde::Deserialize;

/// Salida geométrica del lector. Cajas: `[centro x, centro y, ancho, alto]`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Geometry {
    /// sistema → pentagrama → puntos `[x, arriba, abajo]`
    pub systems: Vec<Vec<Vec<[f32; 3]>>>,
    pub heads: Vec<[f32; 4]>,
    pub bars: Vec<[f32; 4]>,
    /// Silencios `[x, y]` que para el lector eran notas, pero sin saber de qué tono.
    #[serde(default)]
    pub doubtful: Vec<[f32; 2]>,
}

struct Group {
    notes: Vec<usize>,
    measure: usize,
    onset: i64,
    grace: bool,
    x: f32,
    y: f32,
    pitched: bool,
    fixed: bool,
}

struct Column {
    heads: Vec<(f32, f32)>,
    x: f32,
    y: f32,
}

fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

/// Límites verticales de un pentagrama en una `x`.
fn band(line: &[[f32; 3]], x: f32) -> (f32, f32) {
    line.iter()
        .min_by(|a, b| (a[0] - x).abs().total_cmp(&(b[0] - x).abs()))
        .map_or((0.0, 0.0), |p| (p[1], p[2]))
}

fn band_distance(line: &[[f32; 3]], x: f32, y: f32) -> f32 {
    let (top, bottom) = band(line, x);
    (top - y).max(y - bottom).max(0.0)
}

/// Marca los silencios dudosos. Va antes de acomodar, cuando las posiciones aún son las del lector.
fn mark_doubtful(page: &mut Page, geometry: &Geometry) {
    for d in &geometry.doubtful {
        let near = |n: &Note| (n.x - d[0]).abs().max((n.y - d[1]).abs());
        let rests = page.notes.iter_mut().filter(|n| n.pitch.is_none() && !n.whole_measure);
        if let Some(rest) = rests.min_by(|a, b| near(a).total_cmp(&near(b))).filter(|n| near(n) < 2.0) {
            rest.doubtful = true;
        }
    }
}

pub fn snap(page: &mut Page, geometry: &Geometry) {
    mark_doubtful(page, geometry);
    page.systems = geometry
        .systems
        .iter()
        .map(|staffs| System {
            staffs: staffs
                .iter()
                .enumerate()
                .map(|(i, line)| StaffBox {
                    part: i.min(page.parts.len().saturating_sub(1)),
                    staff: 0,
                    x0: line.iter().map(|p| p[0]).fold(f32::MAX, f32::min),
                    x1: line.iter().map(|p| p[0]).fold(0.0, f32::max),
                    y0: line.iter().map(|p| p[1]).fold(f32::MAX, f32::min),
                    y1: line.iter().map(|p| p[2]).fold(0.0, f32::max),
                })
                .collect(),
        })
        .collect();
    if page.systems.is_empty() {
        return;
    }
    let last_system = page.systems.len() - 1;
    for m in &mut page.measures {
        m.system = m.system.min(last_system);
    }

    let head_width = median(&mut geometry.heads.iter().map(|h| h[2]).collect::<Vec<_>>()).max(4.0);

    // Cada cabeza pertenece al pentagrama más cercano.
    let staffs: Vec<(usize, usize, &Vec<[f32; 3]>)> = geometry
        .systems
        .iter()
        .enumerate()
        .flat_map(|(s, lines)| lines.iter().enumerate().map(move |(i, line)| (s, i, line)))
        .collect();
    let mut heads: Vec<Vec<(f32, f32)>> = vec![Vec::new(); staffs.len()];
    for h in &geometry.heads {
        if let Some((i, _)) = staffs
            .iter()
            .enumerate()
            .map(|(i, s)| (i, band_distance(s.2, h[0], h[1])))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            heads[i].push((h[0], h[1]));
        }
    }

    for (i, &(system, staff, _)) in staffs.iter().enumerate() {
        if staff < page.parts.len() {
            let mut groups = groups(page, system, staff);
            let columns = columns(&mut heads[i], head_width);
            align(&mut groups, &columns, head_width);
            place(page, &mut groups, &columns);
        }
    }
    crate::repair::repair(page, geometry);
    measure_bounds(page, geometry);
}

fn groups(page: &Page, system: usize, part: usize) -> Vec<Group> {
    let mut order: Vec<usize> = (0..page.notes.len())
        .filter(|&i| page.notes[i].part == part && page.measures[page.notes[i].measure].system == system)
        .collect();
    order.sort_by_key(|&i| {
        let n = &page.notes[i];
        (n.measure, n.onset, !n.grace, if n.grace { n.id } else { 0 })
    });
    let mut out: Vec<Group> = Vec::new();
    for i in order {
        let n = &page.notes[i];
        match out.last_mut() {
            Some(g) if g.measure == n.measure && g.onset == n.onset && !g.grace && !n.grace => g.notes.push(i),
            _ => out.push(Group {
                notes: vec![i],
                measure: n.measure,
                onset: n.onset,
                grace: n.grace,
                x: 0.0,
                y: 0.0,
                pitched: false,
                fixed: false,
            }),
        }
    }
    for g in &mut out {
        g.pitched = g.notes.iter().any(|&i| page.notes[i].pitch.is_some());
        let real: Vec<usize> =
            g.notes.iter().copied().filter(|&i| !g.pitched || page.notes[i].pitch.is_some()).collect();
        g.x = median(&mut real.iter().map(|&i| page.notes[i].x).collect::<Vec<_>>());
        g.y = real.iter().map(|&i| page.notes[i].y).sum::<f32>() / real.len().max(1) as f32;
    }
    out
}

fn columns(heads: &mut [(f32, f32)], head_width: f32) -> Vec<Column> {
    heads.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Column> = Vec::new();
    for &(x, y) in heads.iter() {
        match out.last_mut() {
            Some(c) if x - c.heads[0].0 < head_width * 0.95 => c.heads.push((x, y)),
            _ => out.push(Column { heads: vec![(x, y)], x, y }),
        }
    }
    for c in &mut out {
        c.x = c.heads.iter().map(|h| h.0).sum::<f32>() / c.heads.len() as f32;
        c.y = c.heads.iter().map(|h| h.1).sum::<f32>() / c.heads.len() as f32;
        c.heads.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    out
}

/// Alineación en orden, como comparar dos textos: emparejar, saltar grupo o saltar columna.
fn align(groups: &mut [Group], columns: &[Column], head_width: f32) {
    let real: Vec<usize> = (0..groups.len()).filter(|&i| groups[i].pitched).collect();
    let (rows, cols) = (real.len(), columns.len());
    const SKIP_GROUP: f32 = 2.5;
    const SKIP_COLUMN: f32 = 1.5;
    let cost = |g: &Group, c: &Column| {
        let dx = (g.x - c.x).abs() / (head_width * 2.0);
        let dy = (g.y - c.y).abs() / (head_width * 4.0);
        let count = (g.notes.len() as f32 - c.heads.len() as f32).abs() * 0.3;
        dx.min(8.0) + dy.min(2.0) + count.min(1.0)
    };
    let mut best = vec![vec![0f32; cols + 1]; rows + 1];
    let mut from = vec![vec![0u8; cols + 1]; rows + 1];
    for r in 0..=rows {
        for c in 0..=cols {
            if r == 0 && c == 0 {
                continue;
            }
            let mut choice = (f32::MAX, 0u8);
            if r > 0 && c > 0 {
                choice = (best[r - 1][c - 1] + cost(&groups[real[r - 1]], &columns[c - 1]), 1);
            }
            if r > 0 && best[r - 1][c] + SKIP_GROUP < choice.0 {
                choice = (best[r - 1][c] + SKIP_GROUP, 2);
            }
            if c > 0 && best[r][c - 1] + SKIP_COLUMN < choice.0 {
                choice = (best[r][c - 1] + SKIP_COLUMN, 3);
            }
            (best[r][c], from[r][c]) = choice;
        }
    }
    let (mut r, mut c) = (rows, cols);
    while r > 0 || c > 0 {
        match from[r][c] {
            1 => {
                r -= 1;
                c -= 1;
                let g = &mut groups[real[r]];
                g.x = columns[c].x;
                g.y = c as f32; // columna asignada; `place` la usa
                g.fixed = true;
            }
            2 => r -= 1,
            _ => c -= 1,
        }
    }
}

fn place(page: &mut Page, groups: &mut [Group], columns: &[Column]) {
    // Los grupos sin cabeza y los silencios quedan entre sus vecinos ya acomodados.
    for i in 0..groups.len() {
        if groups[i].fixed {
            continue;
        }
        let before = (0..i).rev().find(|&j| groups[j].fixed);
        let after = (i + 1..groups.len()).find(|&j| groups[j].fixed);
        let low = before.map_or(f32::MIN, |j| groups[j].x);
        let high = after.map_or(f32::MAX, |j| groups[j].x);
        if groups[i].x <= low || groups[i].x >= high {
            groups[i].x = match (before, after) {
                (Some(b), Some(a)) => low + (high - low) * (i - b) as f32 / (a - b) as f32,
                (Some(b), None) => low + 20.0 * (i - b) as f32,
                (None, Some(a)) => high - 20.0 * (a - i) as f32,
                (None, None) => groups[i].x,
            };
        }
    }
    for g in groups.iter() {
        let mut free: Vec<(f32, f32)> =
            if g.fixed { columns[g.y as usize].heads.clone() } else { Vec::new() };
        let mut notes: Vec<usize> =
            g.notes.iter().copied().filter(|&i| page.notes[i].pitch.is_some()).collect();
        notes.sort_by_key(|&i| {
            let n = &page.notes[i];
            (n.staff, -n.pitch.map_or(0, Pitch::diatonic))
        });
        if notes.len() == free.len() {
            for (&i, &(x, y)) in notes.iter().zip(&free) {
                (page.notes[i].x, page.notes[i].y) = (x, y);
            }
        } else {
            for &i in &notes {
                let n = &mut page.notes[i];
                n.x = g.x;
                if let Some((k, _)) = free
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1.1 - n.y).abs().total_cmp(&(b.1.1 - n.y).abs()))
                {
                    (n.x, n.y) = free.remove(k);
                }
            }
        }
        for &i in &g.notes {
            if page.notes[i].pitch.is_none() {
                page.notes[i].x = g.x;
            }
        }
    }
}

/// Barras de un sistema, de izquierda a derecha: `(x, en cuántos pentagramas se ve)`.
fn system_bars(system: &System, geometry: &Geometry, right: f32) -> Vec<(f32, usize)> {
    let top = system.staffs.iter().map(|s| s.y0).fold(f32::MAX, f32::min) - 10.0;
    let bottom = system.staffs.iter().map(|s| s.y1).fold(0.0, f32::max) + 10.0;
    let mut xs: Vec<f32> =
        geometry.bars.iter().filter(|b| b[1] > top && b[1] < bottom && b[0] < right - 25.0).map(|b| b[0]).collect();
    xs.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, usize)> = Vec::new();
    for x in xs {
        match out.last_mut() {
            Some(last) if x - last.0 < 14.0 => *last = (x, last.1 + 1),
            _ => out.push((x, 1)),
        }
    }
    out
}

fn measure_bounds(page: &mut Page, geometry: &Geometry) {
    let count = page.measures.len();
    // Los silencios no cuentan: su posición es aproximada.
    let span: Vec<(f32, f32)> = (0..count)
        .map(|m| {
            page.notes
                .iter()
                .filter(|n| n.measure == m && n.pitch.is_some())
                .fold((f32::MAX, f32::MIN), |(a, b), n| (a.min(n.x), b.max(n.x)))
        })
        .collect();
    let mut first = 0;
    while first < count {
        let system = page.measures[first].system;
        let len = page.measures[first..].iter().take_while(|m| m.system == system).count();
        let staffs = &page.systems[system].staffs;
        let left = staffs.iter().map(|s| s.x0).fold(f32::MAX, f32::min);
        let right = staffs.iter().map(|s| s.x1).fold(0.0, f32::max);
        let bars = system_bars(&page.systems[system], geometry, right);
        // Una barra que cruza las notas de un compás no puede ser su límite.
        let exact = bars.len() + 1 == len
            && bars.iter().enumerate().all(|(i, (x, _))| {
                span[first + i].1 < x + 12.0 && span[first + i + 1].0 > x - 12.0
            });
        let mut start = left;
        for i in 0..len {
            let m = first + i;
            let end = if i + 1 == len {
                right.max(span[m].1)
            } else if exact {
                bars[i].0
            } else {
                let (a, b) = (span[m].1.max(start), span[m + 1].0.min(right));
                bars.iter()
                    .filter(|(x, _)| *x > a && *x < b)
                    // La barra de verdad se ve en varios pentagramas a la vez; una plica suelta no.
                    .max_by(|p, q| p.1.cmp(&q.1).then(p.0.total_cmp(&q.0)))
                    .map(|(x, _)| *x)
                    .unwrap_or(if b > a { (a + b) / 2.0 } else { a })
            };
            (page.measures[m].x0, page.measures[m].x1) = (start, end);
            start = end;
        }
        first += len.max(1);
    }
}
