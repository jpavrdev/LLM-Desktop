//! Ícones pequenos desenhados com traços, no estilo de linha do Claude Desktop.
//! Cada um é centrado em `c` e cabe num quadrado de 16 a 18 pixels.

use egui::{pos2, Color32, Painter, Pos2, Stroke};

fn pen(color: Color32) -> Stroke {
    Stroke::new(1.6, color)
}

pub fn plus(p: &Painter, c: Pos2, color: Color32) {
    let r = 6.0;
    p.line_segment([pos2(c.x - r, c.y), pos2(c.x + r, c.y)], pen(color));
    p.line_segment([pos2(c.x, c.y - r), pos2(c.x, c.y + r)], pen(color));
}

pub fn search(p: &Painter, c: Pos2, color: Color32) {
    let center = pos2(c.x - 1.5, c.y - 1.5);
    p.circle_stroke(center, 5.0, pen(color));
    p.line_segment(
        [
            pos2(center.x + 3.6, center.y + 3.6),
            pos2(c.x + 6.0, c.y + 6.0),
        ],
        pen(color),
    );
}

pub fn folder(p: &Painter, c: Pos2, color: Color32) {
    let (l, r, t, b) = (c.x - 7.0, c.x + 7.0, c.y - 5.5, c.y + 5.5);
    p.line_segment([pos2(l, b), pos2(l, t)], pen(color));
    p.line_segment([pos2(l, t), pos2(l + 5.0, t)], pen(color));
    p.line_segment([pos2(l + 5.0, t), pos2(l + 7.0, t + 2.5)], pen(color));
    p.line_segment([pos2(l + 7.0, t + 2.5), pos2(r, t + 2.5)], pen(color));
    p.line_segment([pos2(r, t + 2.5), pos2(r, b)], pen(color));
    p.line_segment([pos2(r, b), pos2(l, b)], pen(color));
}

/// Botão de configurações: três sliders.
pub fn settings(p: &Painter, c: Pos2, color: Color32, bg: Color32) {
    for (i, y) in [c.y - 5.0, c.y, c.y + 5.0].into_iter().enumerate() {
        p.line_segment([pos2(c.x - 7.0, y), pos2(c.x + 7.0, y)], pen(color));
        let knob = c.x + [-3.0, 3.5, -1.5][i];
        p.circle_filled(pos2(knob, y), 2.3, bg);
        p.circle_stroke(pos2(knob, y), 2.3, pen(color));
    }
}

pub fn chevron(p: &Painter, c: Pos2, color: Color32, open: bool) {
    let points = if open {
        [
            pos2(c.x - 3.5, c.y - 1.5),
            pos2(c.x, c.y + 2.0),
            pos2(c.x + 3.5, c.y - 1.5),
        ]
    } else {
        [
            pos2(c.x - 1.5, c.y - 3.5),
            pos2(c.x + 2.0, c.y),
            pos2(c.x - 1.5, c.y + 3.5),
        ]
    };
    p.line_segment([points[0], points[1]], pen(color));
    p.line_segment([points[1], points[2]], pen(color));
}

/// Seta para cima: botão de enviar.
pub fn arrow_up(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment(
        [pos2(c.x - 5.0, c.y + 2.0), pos2(c.x, c.y - 3.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x, c.y - 3.0), pos2(c.x + 5.0, c.y + 2.0)],
        pen(color),
    );
    p.line_segment([pos2(c.x, c.y - 3.0), pos2(c.x, c.y + 5.5)], pen(color));
}

pub fn stop(p: &Painter, c: Pos2, color: Color32) {
    p.rect_filled(
        egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0)),
        2.0,
        color,
    );
}

pub fn check(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment(
        [pos2(c.x - 4.0, c.y + 0.5), pos2(c.x - 1.0, c.y + 3.5)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x - 1.0, c.y + 3.5), pos2(c.x + 4.5, c.y - 3.5)],
        pen(color),
    );
}

pub fn cross(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment(
        [pos2(c.x - 4.0, c.y - 4.0), pos2(c.x + 4.0, c.y + 4.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 4.0, c.y - 4.0), pos2(c.x - 4.0, c.y + 4.0)],
        pen(color),
    );
}

/// Alfinete: conversa fixada no topo da lista.
pub fn pin(p: &Painter, c: Pos2, color: Color32) {
    // Cabeça
    p.line_segment(
        [pos2(c.x - 4.5, c.y - 5.0), pos2(c.x + 4.5, c.y - 5.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x - 2.5, c.y - 5.0), pos2(c.x - 2.5, c.y)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 2.5, c.y - 5.0), pos2(c.x + 2.5, c.y)],
        pen(color),
    );
    p.line_segment([pos2(c.x - 2.5, c.y), pos2(c.x + 2.5, c.y)], pen(color));
    // Agulha
    p.line_segment([pos2(c.x, c.y), pos2(c.x, c.y + 5.5)], pen(color));
}

/// Triângulo com um ponto de exclamação: aviso.
pub fn warning(p: &Painter, c: Pos2, color: Color32) {
    let top = pos2(c.x, c.y - 7.0);
    let left = pos2(c.x - 7.5, c.y + 5.5);
    let right = pos2(c.x + 7.5, c.y + 5.5);
    p.line_segment([left, top], pen(color));
    p.line_segment([top, right], pen(color));
    p.line_segment([right, left], pen(color));
    p.line_segment([pos2(c.x, c.y - 2.5), pos2(c.x, c.y + 1.0)], pen(color));
    p.circle_filled(pos2(c.x, c.y + 3.5), 0.9, color);
}

/// Notebook: marca de modelo que roda no próprio computador.
pub fn laptop(p: &Painter, c: Pos2, color: Color32) {
    let (l, r, t, b) = (c.x - 5.5, c.x + 5.5, c.y - 5.0, c.y + 1.5);
    p.line_segment([pos2(l, b), pos2(l, t)], pen(color));
    p.line_segment([pos2(l, t), pos2(r, t)], pen(color));
    p.line_segment([pos2(r, t), pos2(r, b)], pen(color));
    p.line_segment([pos2(r, b), pos2(l, b)], pen(color));
    p.line_segment(
        [pos2(c.x - 7.5, c.y + 4.5), pos2(c.x + 7.5, c.y + 4.5)],
        pen(color),
    );
}

/// Ponto em movimento: indica uma ferramenta em execução.
pub fn pulse(p: &Painter, c: Pos2, color: Color32, time: f64) {
    let phase = (time * 1.6) % 1.0;
    for i in 0..3 {
        let offset = ((phase + i as f64 / 3.0) % 1.0) as f32;
        let alpha = (1.0 - offset) * 0.9 + 0.1;
        p.circle_filled(
            pos2(c.x - 5.0 + offset * 10.0, c.y),
            2.2,
            color.gamma_multiply(alpha),
        );
    }
}

/// Olho: mostra a chave.
pub fn eye(p: &Painter, c: Pos2, color: Color32) {
    let (half_width, height) = (7.5, 4.4);
    let mut upper: Vec<Pos2> = Vec::new();
    let mut lower: Vec<Pos2> = Vec::new();
    for step in 0..=12 {
        let t = step as f32 / 12.0;
        let x = c.x - half_width + 2.0 * half_width * t;
        // Parábola: as pálpebras se encontram nos cantos e abrem no meio.
        let lid = 4.0 * height * t * (1.0 - t);
        upper.push(pos2(x, c.y - lid));
        lower.push(pos2(x, c.y + lid));
    }
    for lid in [upper, lower] {
        for pair in lid.windows(2) {
            p.line_segment([pair[0], pair[1]], pen(color));
        }
    }
    p.circle_stroke(c, 2.0, pen(color));
}

/// Olho cortado: esconde a chave de novo.
pub fn eye_off(p: &Painter, c: Pos2, color: Color32) {
    eye(p, c, color);
    p.line_segment(
        [pos2(c.x - 9.0, c.y + 6.5), pos2(c.x + 9.0, c.y - 6.5)],
        pen(color),
    );
}

/// Globo: botão do navegador embutido.
pub fn globe(p: &Painter, c: Pos2, color: Color32) {
    let r = 7.0;
    p.circle_stroke(c, r, pen(color));
    p.line_segment([pos2(c.x - r, c.y), pos2(c.x + r, c.y)], pen(color));
    // Meridiano central e traços de latitude, que dão a volta da esfera.
    p.line_segment([pos2(c.x, c.y - r), pos2(c.x, c.y + r)], pen(color));
    let mid = |y: f32| {
        let half = (r * r - y * y).sqrt();
        p.line_segment(
            [pos2(c.x - half, c.y + y), pos2(c.x + half, c.y + y)],
            pen(color),
        )
    };
    mid(-3.5);
    mid(3.5);
}

pub fn arrow_left(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment([pos2(c.x + 5.0, c.y), pos2(c.x - 5.0, c.y)], pen(color));
    p.line_segment(
        [pos2(c.x - 5.0, c.y), pos2(c.x - 0.5, c.y - 4.5)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x - 5.0, c.y), pos2(c.x - 0.5, c.y + 4.5)],
        pen(color),
    );
}

pub fn arrow_right(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment([pos2(c.x - 5.0, c.y), pos2(c.x + 5.0, c.y)], pen(color));
    p.line_segment(
        [pos2(c.x + 5.0, c.y), pos2(c.x + 0.5, c.y - 4.5)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 5.0, c.y), pos2(c.x + 0.5, c.y + 4.5)],
        pen(color),
    );
}

pub fn refresh(p: &Painter, c: Pos2, color: Color32) {
    // Arco de quase uma volta, feito de pequenos segmentos.
    let radius = 6.0;
    let mut previous = None;
    for step in 0..=16 {
        let angle =
            -std::f32::consts::FRAC_PI_2 + step as f32 / 16.0 * std::f32::consts::TAU * 0.82;
        let point = pos2(c.x + radius * angle.cos(), c.y + radius * angle.sin());
        if let Some(last) = previous {
            p.line_segment([last, point], pen(color));
        }
        previous = Some(point);
    }
    // Pontas da seta no fim do arco.
    let end = previous.expect("há sempre um último ponto");
    p.line_segment([end, pos2(end.x - 1.5, end.y - 4.0)], pen(color));
    p.line_segment([end, pos2(end.x + 3.5, end.y - 1.5)], pen(color));
}

/// Seta para fora da caixa: abrir no navegador do computador.
pub fn external(p: &Painter, c: Pos2, color: Color32) {
    p.line_segment(
        [pos2(c.x - 6.0, c.y - 1.0), pos2(c.x - 6.0, c.y + 6.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x - 6.0, c.y + 6.0), pos2(c.x + 6.0, c.y + 6.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 6.0, c.y + 6.0), pos2(c.x + 6.0, c.y - 1.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x - 1.0, c.y - 6.0), pos2(c.x + 6.0, c.y - 6.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 6.0, c.y - 6.0), pos2(c.x + 6.0, c.y + 1.0)],
        pen(color),
    );
    p.line_segment(
        [pos2(c.x + 6.0, c.y - 6.0), pos2(c.x - 4.0, c.y + 4.0)],
        pen(color),
    );
}

pub fn dots(p: &Painter, c: Pos2, color: Color32) {
    for dx in [-4.0, 0.0, 4.0] {
        p.circle_filled(pos2(c.x + dx, c.y), 1.4, color);
    }
}

/// Lista com marcadores: três linhas, cada uma com um ponto à esquerda.
pub fn list(p: &Painter, c: Pos2, color: Color32) {
    for (i, y) in [c.y - 5.0, c.y, c.y + 5.0].into_iter().enumerate() {
        p.circle_filled(pos2(c.x - 6.0, y), 1.3, color);
        p.line_segment(
            [pos2(c.x - 2.0, y), pos2(c.x + 6.5 - i as f32 * 1.5, y)],
            pen(color),
        );
    }
}
