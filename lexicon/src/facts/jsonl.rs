use super::model::{EdgeRecord, FactHeader, FactRecord, NodeRecord, UnresolvedRecord};
use super::order;
use super::validate::{self, ValidationError};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct FactStream {
    pub header: FactHeader,
    pub records: Vec<FactRecord>,
}

impl FactStream {
    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        let stream = Self::parse_unvalidated(input)?;
        stream.validate()?;
        Ok(stream)
    }

    pub(crate) fn parse_unvalidated(input: &str) -> Result<Self, ValidationError> {
        let mut lines = input.lines().filter(|line| !line.trim().is_empty());
        let header_line = lines.next().ok_or(ValidationError::EmptyStream)?;
        let header: FactHeader = serde_json::from_str(header_line)
            .map_err(|error| ValidationError::Json(error.to_string()))?;

        let mut records = Vec::new();
        for (offset, line) in lines.enumerate() {
            records.push(parse_record(line, offset + 2)?);
        }

        Ok(Self { header, records })
    }

    pub fn validate(&self) -> Result<(), ValidationError> {
        validate::parts(&self.header, &self.records)
    }

    pub fn canonical_jsonl(&self) -> Result<Vec<u8>, ValidationError> {
        self.validate()?;
        self.jsonl_unchecked()
    }

    pub fn sort_records(&mut self) {
        sort_records_in_place(&mut self.records);
    }

    pub(crate) fn sort_records_for_export(&mut self) -> Result<(), ValidationError> {
        sort_records(&mut self.records)
    }

    pub(crate) fn jsonl_unchecked(&self) -> Result<Vec<u8>, ValidationError> {
        let mut output = Vec::new();
        write_value(&mut output, &self.header)?;
        for record in &self.records {
            output.push(b'\n');
            let value = tagged_record_value(record)?;
            serde_json::to_writer(&mut output, &value)
                .map_err(|error| ValidationError::Json(error.to_string()))?;
        }
        output.push(b'\n');
        Ok(output)
    }
}

fn parse_record(line: &str, line_number: usize) -> Result<FactRecord, ValidationError> {
    let value: Value = serde_json::from_str(line)
        .map_err(|error| ValidationError::RecordJson(line_number, error.to_string()))?;
    record_from_value(value, line_number)
}

pub(crate) fn record_from_value(
    value: Value,
    line_number: usize,
) -> Result<FactRecord, ValidationError> {
    let kind = value
        .get("record")
        .and_then(Value::as_str)
        .ok_or(ValidationError::MissingRecordKind(line_number))?;
    match kind {
        "node" => serde_json::from_value::<NodeRecord>(without_record(value))
            .map(FactRecord::Node)
            .map_err(|error| ValidationError::RecordJson(line_number, error.to_string())),
        "edge" => serde_json::from_value::<EdgeRecord>(without_record(value))
            .map(FactRecord::Edge)
            .map_err(|error| ValidationError::RecordJson(line_number, error.to_string())),
        "unresolved" => serde_json::from_value::<UnresolvedRecord>(without_record(value))
            .map(FactRecord::Unresolved)
            .map_err(|error| ValidationError::RecordJson(line_number, error.to_string())),
        other => Err(ValidationError::UnsupportedRecord(other.to_owned())),
    }
}

fn without_record(mut value: Value) -> Value {
    if let Value::Object(ref mut map) = value {
        map.remove("record");
    }
    value
}

fn tagged_record_value(record: &FactRecord) -> Result<Value, ValidationError> {
    match record {
        FactRecord::Node(value) => tagged_value("node", value),
        FactRecord::Edge(value) => tagged_value("edge", value),
        FactRecord::Unresolved(value) => tagged_value("unresolved", value),
    }
}

pub(crate) fn sort_records(records: &mut [FactRecord]) -> Result<(), ValidationError> {
    sort_records_in_place(records);
    Ok(())
}

const PARALLEL_SORT_THRESHOLD: usize = 16_384;
const MAX_SORT_WORKERS: usize = 16;

fn is_sorted_parallel(records: &[FactRecord], workers: usize) -> bool {
    if records.len() < 2 {
        return true;
    }
    if workers <= 1 || records.len() < PARALLEL_SORT_THRESHOLD {
        return !records
            .windows(2)
            .any(|pair| order::compare(&pair[0], &pair[1]).is_gt());
    }
    let chunk_size = records.len().div_ceil(workers);
    let ranges = (0..records.len())
        .step_by(chunk_size)
        .map(|start| start..(start + chunk_size).min(records.len()))
        .collect::<Vec<_>>();
    std::thread::scope(|scope| {
        let handles = ranges
            .into_iter()
            .map(|range| {
                scope.spawn(move || {
                    let end_inclusive = (range.end + 1).min(records.len());
                    !records[range.start..end_inclusive]
                        .windows(2)
                        .any(|pair| order::compare(&pair[0], &pair[1]).is_gt())
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .all(|handle| handle.join().expect("record order check worker"))
    })
}

fn sort_records_in_place(records: &mut [FactRecord]) {
    if records.len() < 2 {
        return;
    }
    let workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, MAX_SORT_WORKERS);
    if is_sorted_parallel(records, workers) {
        return;
    }
    if workers <= 1 || records.len() < PARALLEL_SORT_THRESHOLD {
        records.sort_unstable_by(order::compare);
        return;
    }
    let max_depth = (usize::BITS - workers.leading_zeros()) as usize + 1;
    parallel_qsort(records, max_depth);
}

fn parallel_qsort(slice: &mut [FactRecord], depth: usize) {
    if slice.len() < PARALLEL_SORT_THRESHOLD || depth == 0 {
        slice.sort_unstable_by(order::compare);
        return;
    }
    let mid = slice.len() / 2;
    let last = slice.len() - 1;
    if order::compare(&slice[mid], &slice[0]).is_lt() {
        slice.swap(0, mid);
    }
    if order::compare(&slice[last], &slice[0]).is_lt() {
        slice.swap(0, last);
    }
    if order::compare(&slice[last], &slice[mid]).is_lt() {
        slice.swap(mid, last);
    }
    slice.swap(mid, last);
    let mut store = 0;
    for index in 0..last {
        if order::compare(&slice[index], &slice[last]).is_lt() {
            slice.swap(store, index);
            store += 1;
        }
    }
    slice.swap(store, last);
    let (left, rest) = slice.split_at_mut(store);
    let (_, right) = rest.split_at_mut(1);
    if left.len() >= PARALLEL_SORT_THRESHOLD && right.len() >= PARALLEL_SORT_THRESHOLD {
        std::thread::scope(|scope| {
            scope.spawn(|| parallel_qsort(left, depth - 1));
            parallel_qsort(right, depth - 1);
        });
    } else {
        parallel_qsort(left, depth - 1);
        parallel_qsort(right, depth - 1);
    }
}

fn tagged_value<T: serde::Serialize>(record: &str, value: &T) -> Result<Value, ValidationError> {
    let Value::Object(map) =
        serde_json::to_value(value).map_err(|error| ValidationError::Json(error.to_string()))?
    else {
        return Err(ValidationError::Json("fact record is not an object".into()));
    };
    let mut sorted = BTreeMap::new();
    for (key, value) in map {
        sorted.insert(key, value);
    }
    sorted.insert("record".into(), Value::String(record.into()));
    serde_json::to_value(sorted).map_err(|error| ValidationError::Json(error.to_string()))
}

fn write_value<T: serde::Serialize>(
    output: &mut Vec<u8>,
    value: &T,
) -> Result<(), ValidationError> {
    let value =
        serde_json::to_value(value).map_err(|error| ValidationError::Json(error.to_string()))?;
    serde_json::to_writer(output, &value).map_err(|error| ValidationError::Json(error.to_string()))
}
