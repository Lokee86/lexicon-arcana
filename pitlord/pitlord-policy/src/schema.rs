use pitlord_core::PitlordError;

pub const POLICY_SCHEMA_V1_BYTES: &[u8] = include_bytes!("../schemas/policy-v1.schema.json");
pub const BASELINE_SCHEMA_V1_BYTES: &[u8] = include_bytes!("../schemas/baseline-v1.schema.json");

/// Returns the embedded Draft 2020-12 JSON Schema bytes for `kind` (`"policy"` or `"baseline"`).
pub fn schema_bytes(kind: &str) -> Result<&'static [u8], PitlordError> {
    match kind {
        "policy" => Ok(POLICY_SCHEMA_V1_BYTES),
        "baseline" => Ok(BASELINE_SCHEMA_V1_BYTES),
        _ => Err(PitlordError::invalid(format!(
            "unsupported schema kind \"{kind}\""
        ))),
    }
}
