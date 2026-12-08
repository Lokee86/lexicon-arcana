mod incremental;
mod jsonl;
mod model;
mod order;
#[cfg(test)]
mod order_tests;
mod path;
mod validate;

pub use jsonl::FactStream;
pub(crate) use jsonl::{record_from_value, sort_records};
pub use model::{EdgeRecord, FactHeader, FactRecord, NodeRecord, SourceSpan, UnresolvedRecord};
pub(crate) use order::compare as compare_records;
pub use validate::ValidationError;

pub(crate) fn validate_parts(
    header: &FactHeader,
    records: &[FactRecord],
) -> Result<(), ValidationError> {
    validate::parts(header, records)
}
