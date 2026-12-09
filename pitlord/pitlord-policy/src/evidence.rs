use crate::model::{Diagnostic, Evidence, Rule};

pub fn diagnostic_from_evidence(rule: &Rule, mut evidence: Vec<Evidence>) -> Option<Diagnostic> {
    if evidence.is_empty() {
        return None;
    }
    sort_evidence(&mut evidence);
    Some(Diagnostic {
        rule_id: rule.id.clone(),
        message: rule.message.clone(),
        severity: rule.severity.clone(),
        evidence,
    })
}

pub fn sort_evidence(evidence: &mut [Evidence]) {
    evidence.sort_by(|left, right| {
        left.source
            .path
            .cmp(&right.source.path)
            .then_with(|| source_line(left).cmp(&source_line(right)))
            .then_with(|| left.source.name.cmp(&right.source.name))
            .then_with(|| left.issue.cmp(&right.issue))
            .then_with(|| left.source_area.cmp(&right.source_area))
            .then_with(|| left.target_area.cmp(&right.target_area))
            .then_with(|| left.relation.cmp(&right.relation))
            .then_with(|| target_path(left).cmp(target_path(right)))
            .then_with(|| target_name(left).cmp(target_name(right)))
    });
}

fn source_line(evidence: &Evidence) -> u32 {
    evidence.source.span.as_ref().map_or(0, |s| s.start_line)
}

fn target_path(evidence: &Evidence) -> &str {
    evidence.target.as_ref().map_or("", |t| t.path.as_str())
}

fn target_name(evidence: &Evidence) -> &str {
    evidence.target.as_ref().map_or("", |t| t.name.as_str())
}
