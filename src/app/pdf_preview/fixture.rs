use std::io::Write;

fn stream(extra: &str, data: &[u8]) -> Vec<u8> {
    let mut bytes = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(b"\nendstream");
    bytes
}

pub(super) fn fixture(font: &str) -> Vec<u8> {
    let objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 400 300] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 8 0 R /Resources << /Font << /F 6 0 R >> /XObject << /Im 7 0 R >> >> >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /CropBox [50 50 350 250] /Rotate 90 /Contents 9 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 256 256] >>".to_vec(),
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /{font} >>").into_bytes(),
        stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /BitsPerComponent 8 /ColorSpace /DeviceRGB",
               &[255,0,0, 0,255,0, 0,0,255, 255,255,0]),
        stream("", b"0.08 0.13 0.24 rg BT /F 19 Tf 36 258 Td (Figure 1    Synthetic samples) Tj ET
            0.5 w 0.8 G 35 110 m 240 110 l 35 170 m 240 170 l 35 230 m 240 230 l S
            0.15 0.2 0.3 RG 1.5 w 35 230 m 35 50 l 240 50 l S
            0.08 0.38 0.74 rg 55 51 40 59 re f
            0.08 0.6 0.51 rg 115 51 40 119 re f
            0.92 0.42 0.12 rg 175 51 40 179 re f
            0.08 0.13 0.24 rg BT /F 12 Tf 70 31 Td (A) Tj 60 0 Td (B) Tj 60 0 Td (C) Tj ET
            q 80 0 0 80 280 160 cm /Im Do Q
            BT /F 11 Tf 280 140 Td (Raster sample) Tj ET"),
        stream("", b"1 0 0 rg 0 0 25 25 re f 0 0 1 rg 75 75 50 50 re f"),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, obj) in objs.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj", i + 1).unwrap();
        pdf.extend_from_slice(obj);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    let size = objs.len() + 1;
    writeln!(pdf, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf
}
