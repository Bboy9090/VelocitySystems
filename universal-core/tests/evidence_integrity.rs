use std::{collections::HashMap, fs};
use universal_core::{
    audit::{verify_merkle, verify_range, MerkleTree},
    export::{BundleManager, EvidenceBundle, EvidenceExporter},
    AuditLog,
};
use serde_json::json;

fn log() -> AuditLog {
    let mut log = AuditLog::new();
    for n in 0..3 {
        log.append("fixture-actor".into(), "read".into(), format!("object-{n}"),
            "allowed".into(), json!({"fixture": n}), "velocity_systems".into());
    }
    log
}
fn export(log: &AuditLog) -> EvidenceBundle {
    EvidenceExporter::export(log, vec![], vec![], vec![], HashMap::new())
}
fn root(bundle: &EvidenceBundle) -> String {
    MerkleTree::from_hashes(bundle.audit_records.iter().map(|r| r.hash.clone()).collect())
        .root_hash().unwrap_or_else(|| "empty".into())
}
#[test]
fn valid_current_and_empty_exports() {
    assert!(EvidenceExporter::verify(&export(&log())));
    assert!(EvidenceExporter::verify(&export(&AuditLog::new())));
}
#[test]
fn historic_v1_single_record_still_verifies() {
    let mut bundle = export(&log());
    bundle.audit_records.truncate(1);
    let r = &mut bundle.audit_records[0];
    r.hash_version = 1;
    r.hash = r.compute_hash_v1();
    bundle.merkle_root = root(&bundle);
    assert!(EvidenceExporter::verify(&bundle));
}
#[test]
fn changed_record_contents_rejected_even_with_unchanged_root() {
    let mut bundle = export(&log());
    bundle.audit_records[1].outcome = "denied".into();
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn broken_link_with_valid_hash_and_recomputed_root_rejected() {
    let mut bundle = export(&log());
    let r = bundle.audit_records.last_mut().unwrap();
    r.previous_hash = "unlinked-fixture".into();
    r.hash = r.compute_hash_v2();
    bundle.merkle_root = root(&bundle);
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn wrong_index_with_valid_hash_and_recomputed_root_rejected() {
    let mut bundle = export(&log());
    let r = bundle.audit_records.last_mut().unwrap();
    r.index = 19;
    r.hash = r.compute_hash_v2();
    bundle.merkle_root = root(&bundle);
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn wrong_genesis_rejected() {
    let mut bundle = export(&log());
    bundle.audit_records.truncate(1);
    let r = &mut bundle.audit_records[0];
    r.previous_hash = "stray".into();
    r.hash = r.compute_hash_v2();
    bundle.merkle_root = root(&bundle);
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn unknown_hash_version_rejected() {
    let mut bundle = export(&log());
    bundle.audit_records[1].hash_version = 99;
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn false_flag_and_mismatched_root_rejected() {
    let mut bundle = export(&log());
    bundle.integrity_verified = false;
    assert!(!EvidenceExporter::verify(&bundle));
    bundle.integrity_verified = true;
    bundle.merkle_root = "not-the-root".into();
    assert!(!EvidenceExporter::verify(&bundle));
}
#[test]
fn merkle_match_does_not_trust_unverified_record_hash_strings() {
    let mut bundle = export(&log());
    assert!(verify_merkle(&bundle.audit_records, &bundle.merkle_root));
    bundle.audit_records[0].actor = "different-fixture".into();
    assert!(!verify_merkle(&bundle.audit_records, &bundle.merkle_root));
}
#[test]
fn out_of_order_range_is_rejected_without_panic() {
    let log = log();
    let result = verify_range(&log, 2, 1);
    assert!(!result.valid);
    assert!(result.merkle_root.is_none());
    assert!(verify_range(&log, 1, 3).valid);
}
struct TempBundle(std::path::PathBuf);
impl TempBundle {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("velocity-fixture-{}.json", uuid::Uuid::new_v4()));
        Self(path)
    }
}
impl Drop for TempBundle {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}
#[test]
fn bundle_load_rejects_altered_serialized_record() {
    let p = TempBundle::new();
    let mut bundle = export(&log());
    BundleManager::save(&bundle, &p.0).unwrap();
    assert!(BundleManager::load(&p.0).is_ok());
    bundle.audit_records[0].outcome = "forged-fixture".into();
    fs::write(&p.0, EvidenceExporter::to_json(&bundle).unwrap()).unwrap();
    assert!(BundleManager::load(&p.0).is_err());
}
#[test]
fn bundle_save_rejects_bad_chain_before_writing() {
    let p = TempBundle::new();
    fs::write(&p.0, b"preserve-synthetic-bytes").unwrap();
    let mut bundle = export(&log());
    bundle.audit_records[0].outcome = "changed".into();
    assert!(BundleManager::save(&bundle, &p.0).is_err());
    assert_eq!(fs::read(&p.0).unwrap(), b"preserve-synthetic-bytes");
}
