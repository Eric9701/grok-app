//! Text-layer PDF extraction for knowledge-base import.
//!
//! Default `pdf-inspector` only: no OCR, PDFium, or ONNX. Scanned and
//! image-only documents stay as explicit errors instead of empty pages.

/// Import cap for a single PDF. Text sources keep the smaller wiki copy limit.
pub const PDF_BYTE_LIMIT: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfMarkdown {
    pub markdown: String,
    pub page_count: u32,
    pub kind: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfTextError {
    TooLarge,
    Scanned,
    Encrypted,
    Empty,
    Parse,
}

impl PdfTextError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "wiki_pdf_too_large",
            Self::Scanned => "wiki_pdf_scanned",
            Self::Encrypted => "wiki_pdf_encrypted",
            Self::Empty => "wiki_pdf_empty",
            Self::Parse => "wiki_pdf_parse",
        }
    }
}

pub fn pdf_bytes_to_markdown(bytes: &[u8]) -> Result<PdfMarkdown, PdfTextError> {
    if bytes.len() > PDF_BYTE_LIMIT {
        return Err(PdfTextError::TooLarge);
    }
    let result = pdf_inspector::process_pdf_mem(bytes).map_err(map_pdf_error)?;
    let kind = kind_name(&result.pdf_type);
    if matches!(
        result.pdf_type,
        pdf_inspector::PdfType::Scanned | pdf_inspector::PdfType::ImageBased
    ) {
        return Err(PdfTextError::Scanned);
    }
    let markdown = result.markdown.unwrap_or_default().trim().to_string();
    if markdown.is_empty() {
        return Err(PdfTextError::Empty);
    }
    Ok(PdfMarkdown {
        markdown,
        page_count: result.page_count,
        kind,
    })
}

fn map_pdf_error(err: pdf_inspector::PdfError) -> PdfTextError {
    match err {
        pdf_inspector::PdfError::Encrypted => PdfTextError::Encrypted,
        _ => PdfTextError::Parse,
    }
}

fn kind_name(kind: &pdf_inspector::PdfType) -> &'static str {
    match kind {
        pdf_inspector::PdfType::TextBased => "text_based",
        pdf_inspector::PdfType::Mixed => "mixed",
        pdf_inspector::PdfType::Scanned => "scanned",
        pdf_inspector::PdfType::ImageBased => "image_based",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bytes_over_the_limit_without_parsing() {
        let mut bytes = vec![0_u8; PDF_BYTE_LIMIT + 1];
        bytes[..8].copy_from_slice(b"%PDF-1.4");
        assert_eq!(
            pdf_bytes_to_markdown(&bytes).unwrap_err(),
            PdfTextError::TooLarge
        );
    }

    #[test]
    fn rejects_a_non_pdf() {
        assert_eq!(
            pdf_bytes_to_markdown(b"not a pdf").unwrap_err(),
            PdfTextError::Parse
        );
    }
}
