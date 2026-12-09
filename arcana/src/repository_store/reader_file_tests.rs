use std::fs;

use crate::repository::{NodeKey, repository_artifact_checksum};
use crate::synthetic::NodeId;

use super::format::{RepositoryHeader, SectionKind};
use super::writer_test_support::{cleanup, sample_facts, temp_path};
use super::{
    RepositoryStore, RepositoryStoreFile, RepositoryStoreReadError, Sha256Identity,
    write_repository_store,
};

#[test]
fn file_reader_matches_incremental_owned_node_lookup_without_retaining_store_bytes() {
    let path = temp_path("reader-file-incremental");
    write_repository_store(&path, &sample_facts()).unwrap();

    let memory = RepositoryStore::open(&path).unwrap();
    let expected = memory
        .owned_node_keys(&[r"src\a.rs".to_owned(), "missing.rs".to_owned()])
        .unwrap();

    let bytes = fs::read(&path).unwrap();
    let expected_checksum = repository_artifact_checksum(&bytes);
    drop(bytes);

    let mut file = RepositoryStoreFile::open(&path).unwrap();
    assert_eq!(file.artifact_checksum(), expected_checksum);
    assert_eq!(
        file.owned_node_keys(&[r"src\a.rs".to_owned(), "missing.rs".to_owned()])
            .unwrap(),
        expected
    );
    assert_eq!(expected, vec![NodeKey::from_u64(2), NodeKey::from_u64(3)]);

    cleanup(&[&path]);
}

#[test]
fn file_reader_matches_incremental_owned_facts_for_all_contribution_kinds() {
    let path = temp_path("reader-file-owned-facts");
    write_repository_store(&path, &sample_facts()).unwrap();

    let memory = RepositoryStore::open(&path).unwrap();
    let expected = memory
        .owned_facts(&[
            r"src\a.rs".to_owned(),
            "src/a.rs".to_owned(),
            "missing.rs".to_owned(),
        ])
        .unwrap()
        .canonicalized();

    let mut file = RepositoryStoreFile::open(&path).unwrap();
    let actual = file
        .owned_facts(&[
            "src/a.rs".to_owned(),
            r"src\a.rs".to_owned(),
            "missing.rs".to_owned(),
        ])
        .unwrap()
        .canonicalized();

    assert_eq!(actual, expected);
    assert_eq!(actual.nodes.len(), 3);
    assert_eq!(actual.edges.len(), 3);
    assert_eq!(actual.unresolved.len(), 2);
    assert!(actual.nodes.iter().all(|node| node.path == "src/a.rs"));

    let missing = file.owned_facts(&["missing.rs".to_owned()]).unwrap();
    assert!(missing.nodes.is_empty());
    assert!(missing.edges.is_empty());
    assert!(missing.unresolved.is_empty());

    cleanup(&[&path]);
}

#[test]
fn file_reader_rejects_section_corruption_during_streaming_validation() {
    let path = temp_path("reader-file-corrupt");
    write_repository_store(&path, &sample_facts()).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    let header = RepositoryHeader::decode(&bytes).unwrap();
    bytes[header.section(SectionKind::Nodes).offset as usize] ^= 0x80;
    fs::write(&path, bytes).unwrap();

    assert!(matches!(
        RepositoryStoreFile::open(&path),
        Err(RepositoryStoreReadError::SectionChecksum(
            SectionKind::Nodes
        ))
    ));

    cleanup(&[&path]);
}

#[test]
fn file_reader_validates_node_key_and_full_external_identity() {
    let path = temp_path("reader-file-identity");
    write_repository_store(&path, &sample_facts()).unwrap();

    let expected = Sha256Identity::parse(&format!("sha256:{}", "ab".repeat(32))).unwrap();
    let wrong = Sha256Identity::parse(&format!("sha256:{}", "cd".repeat(32))).unwrap();
    let mut file = RepositoryStoreFile::open(&path).unwrap();

    assert!(file.contains_node_key(NodeKey::from_u64(3)).unwrap());
    assert_eq!(file.node_id(NodeKey::from_u64(3)).unwrap(), Some(NodeId(2)));
    assert_eq!(file.node_id(NodeKey::from_u64(99)).unwrap(), None);
    assert!(!file.contains_node_key(NodeKey::from_u64(99)).unwrap());
    assert!(
        file.contains_node_identity(NodeKey::from_u64(3), expected)
            .unwrap()
    );
    assert!(
        !file
            .contains_node_identity(NodeKey::from_u64(3), wrong)
            .unwrap()
    );
    assert!(
        !file
            .contains_node_identity(NodeKey::from_u64(4), expected)
            .unwrap()
    );

    cleanup(&[&path]);
}

#[test]
fn query_indexes_scans_and_metadata_match_the_canonical_catalogue() {
    let path = temp_path("reader-file-query-parity");
    let facts = sample_facts();
    write_repository_store(&path, &facts).unwrap();
    let compiled = crate::repository::compile_repository_facts(&facts).unwrap();
    let catalogue = &compiled.catalogue;
    let mut file = RepositoryStoreFile::open(&path).unwrap();
    for entry in catalogue.entries() {
        assert_eq!(file.entry(entry.node_id).unwrap().as_ref(), Some(entry));
        assert_eq!(
            file.node_ids_by_name(&entry.fact.name).unwrap(),
            catalogue.node_ids_by_name(&entry.fact.name)
        );
        assert_eq!(
            file.node_ids_by_path(&entry.fact.path).unwrap(),
            catalogue.node_ids_by_path(&entry.fact.path).unwrap()
        );
        assert_eq!(
            file.node_ids_by_kind(&entry.fact.kind).unwrap(),
            catalogue.node_ids_by_kind(&entry.fact.kind)
        );
    }
    for prefix in ["src", "src/a.rs", "src/a", "missing"] {
        assert_eq!(
            file.node_ids_by_path_prefix(prefix).unwrap(),
            catalogue.node_ids_by_path_prefix(prefix).unwrap()
        );
    }
    assert!(file.entry(NodeId(file.node_count())).unwrap().is_none());
    for key in [NodeKey(1), NodeKey(2), NodeKey(3), NodeKey(99)] {
        let range = file.unresolved_range(key).unwrap();
        let actual = range
            .map(|i| file.unresolved(i).unwrap())
            .collect::<Vec<_>>();
        let expected = facts
            .unresolved
            .iter()
            .filter(|reference| reference.source == key)
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
    let (count, matches) = file.search_matches("a", 1).unwrap();
    let (all_count, all) = file.search_matches("a", usize::MAX).unwrap();
    assert_eq!(count, all_count);
    assert_eq!(matches, all.into_iter().take(1).collect::<Vec<_>>());
    assert_eq!(file.search_matches("a", 0).unwrap().0, count);
    assert!(
        file.search_matches("no-such-text", 10)
            .unwrap()
            .1
            .is_empty()
    );
    cleanup(&[&path]);
}

#[test]
fn bulk_load_entries_and_kinds_match_single_entry_reads() {
    use crate::repository::{NodeFact, NodeKind, RepositoryFacts, SourceSpan};

    let path = temp_path("reader-file-bulk-load");
    let mut facts = RepositoryFacts::default();
    for index in 0_u64..300 {
        let file_path = format!("src/mod_{:03}.py", index % 20);
        facts.nodes.push(NodeFact {
            key: NodeKey::from_u64(index + 1),
            external_identity: None,
            kind: if index % 3 == 0 {
                NodeKind::Function
            } else {
                NodeKind::Method
            },
            path: file_path.clone(),
            name: format!("sym_{index}"),
            qualified_name: format!("mod_{}.sym_{index}", index % 20),
            content_id: None,
            span: Some(SourceSpan {
                path: file_path,
                start_line: (index as u32) + 1,
                start_column: 1,
                end_line: (index as u32) + 2,
                end_column: 10,
            }),
        });
    }
    write_repository_store(&path, &facts).unwrap();

    let mut file = RepositoryStoreFile::open(&path).unwrap();
    let ids: Vec<NodeId> = (0..file.node_count()).map(NodeId).collect();
    assert!(ids.len() >= 256);

    let single: Vec<_> = ids
        .iter()
        .map(|&id| file.entry(id).unwrap().unwrap())
        .collect();
    let bulk = file.load_entries(&ids).unwrap();
    assert_eq!(bulk, single);

    let kinds_and_paths = file.load_node_kinds_and_paths(&ids).unwrap();
    let expected_kp: Vec<_> = single
        .iter()
        .map(|entry| (entry.fact.kind.as_str(), entry.fact.path.clone()))
        .collect();
    assert_eq!(kinds_and_paths, expected_kp);

    cleanup(&[&path]);
}
