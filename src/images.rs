//! Imagens que o usuário cola ou anexa. Elas ficam guardadas dentro da
//! conversa, em PNG, e vão ao modelo como imagem, para ele ver.

use crate::model::Block;
use base64::Engine;
use egui::{Color32, ColorImage};
use std::path::{Path, PathBuf};

/// Até quantos pixels tem o lado maior de uma imagem que vai ao modelo. As
/// maiores são reduzidas antes: o serviço cobra pelo tamanho da imagem, e
/// acima disso ele mesmo reduz do lado de lá.
pub const LONGEST_SIDE: usize = 1568;

/// Até quanto pesa, em bytes, um arquivo de imagem anexado.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// O lado maior da miniatura que aparece na caixa de mensagem.
const THUMB_SIDE: usize = 168;

/// Se o arquivo é de um tipo de imagem que os serviços aceitam, e de qual.
pub fn media_type(path: &Path) -> Option<&'static str> {
    match crate::extract::extension(path).as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Uma imagem pronta para anexar: em PNG, reduzida se era grande.
#[derive(Debug)]
pub struct Picture {
    pub name: String,
    pub png: Vec<u8>,
}

/// Prepara uma imagem que estava na área de transferência.
pub fn from_clipboard(image: &ColorImage) -> Result<Picture, String> {
    let size = image.size;
    if size[0] == 0 || size[1] == 0 || image.pixels.len() != size[0] * size[1] {
        return Err("a imagem veio vazia da área de transferência".to_string());
    }
    let (size, pixels) = shrink(size, &image.pixels, LONGEST_SIDE);
    Ok(Picture {
        name: print_name(),
        png: encode_png(size, &pixels)?,
    })
}

/// O nome de um print colado, pela hora em que foi colado.
fn print_name() -> String {
    format!(
        "Print {}.png",
        chrono::Local::now().format("%d-%m %H-%M-%S")
    )
}

/// A pasta em que os prints colados esperam o envio.
fn prints_dir() -> PathBuf {
    std::env::temp_dir().join("glm-desktop-prints")
}

/// Se o arquivo é um print colado que ainda espera o envio.
pub fn is_pasted(path: &Path) -> bool {
    path.parent().is_some_and(|parent| parent == prints_dir())
}

/// Guarda uma imagem colada em arquivo, para ser anexada como qualquer outro.
/// O arquivo some depois do envio; a imagem fica na conversa.
pub fn save_pasted(image: &ColorImage) -> Result<PathBuf, String> {
    let picture = from_clipboard(image)?;
    let dir = prints_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Dois prints no mesmo segundo não podem ter o mesmo nome.
    let stem = picture.name.trim_end_matches(".png").to_string();
    let mut path = dir.join(&picture.name);
    let mut copy = 1;
    while path.exists() {
        copy += 1;
        path = dir.join(format!("{stem} ({copy}).png"));
    }
    std::fs::write(&path, &picture.png).map_err(|e| e.to_string())?;
    Ok(path)
}

/// A imagem de um arquivo anexado, no bloco que vai na mensagem.
pub fn block_for(path: &Path) -> Result<Block, String> {
    let media_type = media_type(path)
        .ok_or_else(|| "não é um tipo de imagem que os serviços aceitam".to_string())?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "a imagem pesa mais de {} MB",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(Block::Image {
        name: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        media_type: media_type.to_string(),
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// A miniatura de um arquivo PNG, para a caixa de mensagem. `None` se não deu
/// para ler.
pub fn thumbnail(path: &Path) -> Option<ColorImage> {
    let bytes = std::fs::read(path).ok()?;
    let image = decode_png(&bytes).ok()?;
    let (size, pixels) = shrink(image.size, &image.pixels, THUMB_SIDE);
    Some(ColorImage::new(size, pixels))
}

/// Lê um PNG de 8 bits para pixels.
pub fn decode_png(bytes: &[u8]) -> Result<ColorImage, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0u8; reader.output_buffer_size().ok_or("imagem grande demais")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    let (width, height) = (info.width as usize, info.height as usize);
    let pixels: Vec<Color32> = match reader.output_color_type() {
        (png::ColorType::Grayscale, png::BitDepth::Eight) => buffer[..width * height]
            .iter()
            .map(|&c| Color32::from_gray(c))
            .collect(),
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => buffer[..width * height * 2]
            .chunks(2)
            .map(|p| Color32::from_rgba_unmultiplied(p[0], p[0], p[0], p[1]))
            .collect(),
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            ColorImage::from_rgb([width, height], &buffer[..width * height * 3]).pixels
        }
        (png::ColorType::Rgba, png::BitDepth::Eight) => buffer[..width * height * 4]
            .chunks(4)
            .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
            .collect(),
        _ => return Err("este tipo de PNG não é suportado".to_string()),
    };
    Ok(ColorImage::new([width, height], pixels))
}

/// Codifica os pixels em PNG, sem canal alfa: o que era transparente vai
/// sobre fundo branco.
pub fn encode_png(size: [usize; 2], pixels: &[Color32]) -> Result<Vec<u8>, String> {
    let mut rgb = Vec::with_capacity(pixels.len() * 3);
    for pixel in pixels {
        // A cor vem multiplicada pela transparência; sobre branco, soma o que falta.
        for channel in [pixel.r(), pixel.g(), pixel.b()] {
            rgb.push(channel.saturating_add(255 - pixel.a()));
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size[0] as u32, size[1] as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    drop(writer);
    Ok(out)
}

/// Reduz a imagem, se o lado maior passa de `longest`, para caber nele. Cada
/// pixel novo é a média dos antigos que cobre, sobre fundo branco.
pub fn shrink(size: [usize; 2], pixels: &[Color32], longest: usize) -> ([usize; 2], Vec<Color32>) {
    let longest_now = size[0].max(size[1]);
    if longest_now <= longest || size[0] == 0 || size[1] == 0 {
        return (size, pixels.to_vec());
    }
    let scale = longest as f64 / longest_now as f64;
    let fit = |side: usize| ((side as f64 * scale).floor() as usize).max(1);
    let to = [fit(size[0]), fit(size[1])];
    let mut out = Vec::with_capacity(to[0] * to[1]);
    for y in 0..to[1] {
        let (top, bottom) = (y as f64 / scale, (y + 1) as f64 / scale);
        for x in 0..to[0] {
            let (left, right) = (x as f64 / scale, (x + 1) as f64 / scale);
            out.push(average(size, pixels, left, top, right, bottom));
        }
    }
    (to, out)
}

/// A média das cores de um retângulo, cujos cantos podem cair fora da grade.
fn average(
    size: [usize; 2],
    pixels: &[Color32],
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
) -> Color32 {
    let (mut red, mut green, mut blue, mut alpha, mut weight) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for y in top.floor() as usize..bottom.ceil() as usize {
        if y >= size[1] {
            break;
        }
        let in_row = (y as f64 + 1.0).min(bottom) - (y as f64).max(top);
        if in_row <= 0.0 {
            continue;
        }
        for x in left.floor() as usize..right.ceil() as usize {
            if x >= size[0] {
                break;
            }
            let in_column = (x as f64 + 1.0).min(right) - (x as f64).max(left);
            let share = in_row * in_column;
            if share <= 0.0 {
                continue;
            }
            let pixel = pixels[y * size[0] + x];
            red += f64::from(pixel.r()) * share;
            green += f64::from(pixel.g()) * share;
            blue += f64::from(pixel.b()) * share;
            alpha += f64::from(pixel.a()) * share;
            weight += share;
        }
    }
    if weight == 0.0 {
        return Color32::WHITE;
    }
    // Sobre fundo branco: a cor média mais o que faltava da transparência.
    let over_white = |channel: f64| channel / weight + 255.0 - alpha / weight;
    Color32::from_rgb(
        over_white(red).round().clamp(0.0, 255.0) as u8,
        over_white(green).round().clamp(0.0, 255.0) as u8,
        over_white(blue).round().clamp(0.0, 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;

    fn solid(size: [usize; 2], color: Color32) -> ColorImage {
        ColorImage::new(size, vec![color; size[0] * size[1]])
    }

    /// Uma pasta temporária própria, para os arquivos dos testes.
    fn scratch() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("glm-desktop-imagens-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn big_images_shrink_to_the_longest_side() {
        assert_eq!(shrink([800, 600], &[Color32::WHITE; 1], 1568).0, [800, 600]);
        let filled = |size: [usize; 2]| vec![Color32::WHITE; size[0] * size[1]];
        assert_eq!(
            shrink([1920, 1080], &filled([1920, 1080]), 1568).0,
            [1568, 882]
        );
        assert_eq!(
            shrink([1080, 1920], &filled([1080, 1920]), 1568).0,
            [882, 1568]
        );
        assert_eq!(
            shrink([4000, 100], &filled([4000, 100]), 1568).0,
            [1568, 39]
        );
    }

    #[test]
    fn shrinking_keeps_the_colors() {
        let band = |column: usize| match column {
            0 => Color32::from_rgb(200, 10, 10),
            1 => Color32::from_rgb(10, 200, 10),
            2 => Color32::from_rgb(10, 10, 200),
            _ => Color32::from_rgb(220, 220, 10),
        };
        // Quatro faixas verticais: vermelho, verde, azul e amarelo.
        let size = [3136, 4];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for _ in 0..size[1] {
            for x in 0..size[0] {
                pixels.push(band(x / (size[0] / 4)));
            }
        }
        let (to, out) = shrink(size, &pixels, 1568);
        assert_eq!(to, [1568, 2]);
        for (index, pixel) in out.iter().enumerate() {
            let expected = band((index % to[0]) / (to[0] / 4));
            let (r, g, b) = (pixel.r() as i16, pixel.g() as i16, pixel.b() as i16);
            let (er, eg, eb) = (
                expected.r() as i16,
                expected.g() as i16,
                expected.b() as i16,
            );
            assert!(
                (r - er).abs() <= 1 && (g - eg).abs() <= 1 && (b - eb).abs() <= 1,
                "pixel {index}: {pixel:?}, esperado {expected:?}"
            );
        }
    }

    #[test]
    fn png_round_trips_and_transparency_goes_white() {
        let pixels = [
            Color32::from_rgb(200, 10, 10),
            Color32::from_rgba_unmultiplied(0, 0, 0, 0),
            Color32::from_rgba_unmultiplied(0, 0, 255, 128),
            Color32::from_gray(90),
        ];
        let png = encode_png([2, 2], &pixels).unwrap();
        // Assinatura de um arquivo PNG.
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let back = decode_png(&png).unwrap();
        assert_eq!(back.size, [2, 2]);
        assert_eq!(back.pixels[0], Color32::from_rgb(200, 10, 10));
        assert_eq!(back.pixels[1], Color32::WHITE);
        // Azul pela metade, sobre branco: um azul claro.
        let half = back.pixels[2];
        assert!(
            half.b() == 255 && (120..=135).contains(&half.r()) && half.r() == half.g(),
            "{half:?}"
        );
        assert_eq!(back.pixels[3], Color32::from_gray(90));
    }

    #[test]
    fn a_pasted_image_is_saved_and_becomes_a_block() {
        let image = solid([1920, 1080], Color32::from_rgb(30, 140, 60));
        let path = save_pasted(&image).unwrap();
        assert!(is_pasted(&path), "{}", path.display());
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("Print "));
        // O arquivo já está reduzido.
        let thumb = thumbnail(&path).unwrap();
        assert_eq!(thumb.size, [168, 94]);
        let saved = decode_png(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.size, [1568, 882]);
        assert_eq!(saved.pixels[0], Color32::from_rgb(30, 140, 60));

        let Block::Image {
            media_type: kind,
            data,
            ..
        } = block_for(&path).unwrap()
        else {
            panic!("deveria virar um bloco de imagem");
        };
        assert_eq!(kind, "image/png");
        assert_eq!(
            STANDARD.decode(data).unwrap(),
            std::fs::read(&path).unwrap()
        );
        std::fs::remove_file(&path).unwrap();

        // Arquivos de imagem por extensão, e o limite de tamanho.
        let dir = scratch();
        for (name, kind) in [
            ("a.PNG", "image/png"),
            ("b.jpg", "image/jpeg"),
            ("c.jpeg", "image/jpeg"),
            ("d.gif", "image/gif"),
            ("e.webp", "image/webp"),
        ] {
            assert_eq!(media_type(&dir.join(name)), Some(kind));
        }
        assert_eq!(media_type(&dir.join("f.bmp")), None);
        assert_eq!(media_type(&dir.join("g.txt")), None);
        let big = dir.join("grande.png");
        std::fs::write(&big, vec![0u8; MAX_FILE_BYTES as usize + 1]).unwrap();
        let error = block_for(&big).unwrap_err();
        assert!(error.contains("mais de 4 MB"), "{error}");
        assert!(!is_pasted(&big), "só os prints colados esperam o envio");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_empty_clipboard_image_is_refused() {
        let error = from_clipboard(&ColorImage::new([0, 10], Vec::new())).unwrap_err();
        assert!(error.contains("vazia"), "{error}");
    }
}
