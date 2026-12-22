//! Amplificador de la guitarra eléctrica: compuerta, saturación de bulbos, bocina y cuarto.

use std::f32::consts::TAU;

/// Filtro de segundo orden (fórmulas de Robert Bristow-Johnson).
#[derive(Clone, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self { b: b.map(|v| v / a[0]), a: [a[1] / a[0], a[2] / a[0]], z: [0.0; 2] }
    }

    fn low_pass(rate: f32, hz: f32, q: f32) -> Self {
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        Self::new([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    fn high_pass(rate: f32, hz: f32, q: f32) -> Self {
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        Self::new([(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    fn peak(rate: f32, hz: f32, q: f32, db: f32) -> Self {
        let (sin, cos) = (TAU * hz / rate).sin_cos();
        let (alpha, g) = (sin / (2.0 * q), 10f32.powf(db / 40.0));
        Self::new([1.0 + alpha * g, -2.0 * cos, 1.0 - alpha * g], [1.0 + alpha / g, -2.0 * cos, 1.0 - alpha / g])
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Eco corto con realimentación.
struct Comb {
    line: Vec<f32>,
    at: usize,
    feedback: f32,
    dull: f32,
}

impl Comb {
    fn new(rate: f32, ms: f32, feedback: f32) -> Self {
        Self { line: vec![0.0; (rate * ms / 1000.0) as usize + 1], at: 0, feedback, dull: 0.0 }
    }

    fn run(&mut self, x: f32) -> f32 {
        let out = self.line[self.at];
        self.dull += 0.45 * (out - self.dull);
        self.line[self.at] = x + self.dull * self.feedback;
        self.at = (self.at + 1) % self.line.len();
        out
    }
}

/// La saturación se calcula a esta cantidad de veces la frecuencia, para que no chille.
const OVERSAMPLING: usize = 4;

pub struct Amp {
    tighten: Biquad,
    tone: Biquad,
    up: [Biquad; 2],
    between: Biquad,
    down: [Biquad; 2],
    cabinet: [Biquad; 5],
    room: [[Comb; 3]; 2],
    level: f32,
    fall: f32,
}

impl Amp {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        let fast = rate * OVERSAMPLING as f32;
        let edge = 0.42 * rate;
        let steep = |q| Biquad::low_pass(fast, edge, q);
        let room = |ms: [f32; 3]| ms.map(|ms| Comb::new(rate, ms, 0.62));
        Self {
            // Sin retumbo ni filo antes de saturar: así canta en vez de raspar.
            tighten: Biquad::high_pass(rate, 80.0, 0.7),
            tone: Biquad::low_pass(rate, 1200.0, 0.6),
            up: [steep(0.54), steep(1.31)],
            between: Biquad::high_pass(fast, 60.0, 0.7),
            down: [steep(0.54), steep(1.31)],
            // Bocina de 12 pulgadas: cuerpo, presencia y casi nada arriba de 5 kHz.
            cabinet: [
                Biquad::high_pass(rate, 85.0, 0.8),
                Biquad::peak(rate, 420.0, 0.9, -3.0),
                Biquad::peak(rate, 2600.0, 1.1, 5.0),
                Biquad::low_pass(rate, 4900.0, 0.54),
                Biquad::low_pass(rate, 4900.0, 1.31),
            ],
            room: [room([29.7, 37.1, 43.3]), room([31.3, 39.7, 45.1])],
            level: 0.0,
            fall: (-1.0 / (0.08 * rate)).exp(),
        }
    }

    /// Recibe la cuerda limpia y la deja como sale de la bocina.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let x = (*l + *r) * 0.5;
            // Compuerta: al soltar la nota no se queda zumbando.
            self.level = x.abs().max(self.level * self.fall);
            let gate = (self.level / 0.0006).min(1.0).powi(2);
            let x = self.tighten.run(x);
            let x = self.tone.run(x) * gate;
            let mut y = 0.0;
            for k in 0..OVERSAMPLING {
                let mut s = if k == 0 { x * OVERSAMPLING as f32 } else { 0.0 };
                for f in &mut self.up {
                    s = f.run(s);
                }
                // Dos etapas; la primera es dispareja, como un bulbo, y da armónicos pares.
                let s = (s * PREAMP + 0.25).tanh() - 0.244_918_66;
                let s = (self.between.run(s) * 2.2).tanh();
                y = s;
                for f in &mut self.down {
                    y = f.run(y);
                }
            }
            for f in &mut self.cabinet {
                y = f.run(y);
            }
            let wet = |room: &mut [Comb; 3]| room.iter_mut().map(|c| c.run(y)).sum::<f32>() * 0.055;
            *l = (y + wet(&mut self.room[0])) * LEVEL;
            *r = (y + wet(&mut self.room[1])) * LEVEL;
        }
    }
}

const PREAMP: f32 = 400.0;
/// Deja la guitarra tan fuerte como los demás instrumentos.
const LEVEL: f32 = 0.034;
