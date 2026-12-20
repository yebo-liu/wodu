//! The pictures of a paragraph.

/// The pictures in the final text of `para`, in order.
pub(crate) fn of(para: &docx_rs::Paragraph) -> impl Iterator<Item = &docx_rs::Pic> {
    let mut runs = Vec::new();
    collect_shown_runs(&para.children, &mut runs);
    runs.into_iter()
        .flat_map(|run| &run.children)
        .filter_map(|child| match child {
            docx_rs::RunChild::Drawing(drawing) => match &drawing.data {
                Some(docx_rs::DrawingData::Pic(pic)) => Some(pic),
                _ => None,
            },
            _ => None,
        })
}

/// The runs of a paragraph that are part of its final text: top-level runs
/// and those inside insertions, hyperlinks and content controls (deletions
/// are left out).
pub(crate) fn collect_shown_runs<'p>(
    children: &'p [docx_rs::ParagraphChild],
    runs: &mut Vec<&'p docx_rs::Run>,
) {
    for child in children {
        match child {
            docx_rs::ParagraphChild::Run(run) => runs.push(run),
            docx_rs::ParagraphChild::Insert(insert) => {
                for child in &insert.children {
                    if let docx_rs::InsertChild::Run(run) = child {
                        runs.push(run);
                    }
                }
            }
            docx_rs::ParagraphChild::Hyperlink(link) => collect_shown_runs(&link.children, runs),
            docx_rs::ParagraphChild::StructuredDataTag(sdt) => {
                for child in &sdt.children {
                    match child {
                        docx_rs::StructuredDataTagChild::Run(run) => runs.push(run),
                        docx_rs::StructuredDataTagChild::Paragraph(para) => {
                            collect_shown_runs(&para.children, runs)
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}
