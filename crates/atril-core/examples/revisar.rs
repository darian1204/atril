//! Resume lecturas: `cargo run --release --example revisar -- <base>...` lee `<base>.musicxml` y `<base>.json`.
use atril_core::{check, musicxml, snap};

fn main() {
    for base in std::env::args().skip(1) {
        let text = |ext: &str| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        let mut page = musicxml::parse(&text("musicxml")).unwrap();
        check::normalize(&mut page, true);
        snap::snap(&mut page, &serde_json::from_str(&text("json")).unwrap());
        let bad: Vec<String> = (0..page.parts.len())
            .map(|p| check::suspicious(&page, p, false).iter().filter(|b| **b).count().to_string())
            .collect();
        let out = page.notes.iter().filter(|n| n.pitch.is_some());
        let narrow = page.measures.iter().filter(|m| m.x1 - m.x0 < 25.0).count();
        let time = page.measures.first().map_or(String::new(), |m| format!("{}/{}", m.beats, m.beat_type));
        println!(
            "{:<14} notas {:>4}  compases {:>3} ({time})  por revisar {:<9} aplastados {narrow}",
            base.rsplit(['/', '\\']).next().unwrap(),
            out.count(),
            page.measures.len(),
            bad.join("+"),
        );
        std::fs::write(format!("{base}.page.json"), serde_json::to_string(&page).unwrap()).unwrap();
    }
}
