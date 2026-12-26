// Universal Core: Append-Only Audit Writer
// This module is doctrine-agnostic and always records reality.

use serde::{Deserialize, Serialize};
use sha2::{Sha256, Digest};
use std::time::{SystemTime, UNIX_EPOCH};

fn default_legacy_hash_version() -> u8 {
    1
}

/// Immutable audit record that cannot be altered
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    /// Audit hash framing version (1 = legacy unprefixed, 2 = 8-byte BE length-prefixed)
    #[serde(default = "default_legacy_hash_version")]
    pub hash_version: u8,
    /// Sequential index in the chain
    pub index: u64,
    /// Previous record's hash (forms chain)
    pub previous_hash: String,
    /// Current record's hash
    pub hash: String,
    /// Unix timestamp (nanoseconds)
    pub timestamp: u128,
    /// Actor who performed the action
    pub actor: String,
    /// Action performed
    pub action: String,
    /// Resource affected
    pub resource: String,
    /// Outcome (success/failure/denied)
    pub outcome: String,
    /// Raw event data (JSON)
    pub event_data: serde_json::Value,
    /// Doctrine context (phoenix_forge or velocity_systems)
    pub doctrine: String,
    /// Whether this was surfaced to user (doctrine-dependent)
    pub surfaced: bool,
}

impl AuditRecord {
    /// Create a new audit record and compute its hash
    pub fn new(
        index: u64,
        previous_hash: String,
        actor: String,
        action: String,
        resource: String,
        outcome: String,
        event_data: serde_json::Value,
        doctrine: String,
    ) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let mut record = Self {
            hash_version: 2,
            index,
            previous_hash,
            hash: String::new(), // Will compute
            timestamp,
            actor,
            action,
            resource,
            outcome,
            event_data,
            doctrine,
            surfaced: false, // Doctrine layer controls this
        };

        record.hash = record.compute_hash_v2();
        record
    }

    /// Legacy v1 SHA-256 hash format (unprefixed concatenation for historical records)
    pub fn compute_hash_v1(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.index.to_string().as_bytes());
        hasher.update(self.previous_hash.as_bytes());
        hasher.update(self.timestamp.to_string().as_bytes());
        hasher.update(self.actor.as_bytes());
        hasher.update(self.action.as_bytes());
        hasher.update(self.resource.as_bytes());
        hasher.update(self.outcome.as_bytes());
        hasher.update(serde_json::to_string(&self.event_data).unwrap().as_bytes());
        hasher.update(self.doctrine.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    /// Canonical v2 SHA-256 hash format with 8-byte big-endian length framing
    pub fn compute_hash_v2(&self) -> String {
        // Every field is length-prefixed (8-byte big-endian) so adjacent fields
        // cannot be re-split (e.g. actor "ab"+action "c" vs "a"+"bc") without
        // changing the hash.
        fn field(hasher: &mut Sha256, bytes: &[u8]) {
            hasher.update((bytes.len() as u64).to_be_bytes());
            hasher.update(bytes);
        }
        let mut hasher = Sha256::new();
        field(&mut hasher, self.index.to_string().as_bytes());
        field(&mut hasher, self.previous_hash.as_bytes());
        field(&mut hasher, self.timestamp.to_string().as_bytes());
        field(&mut hasher, self.actor.as_bytes());
        field(&mut hasher, self.action.as_bytes());
        field(&mut hasher, self.resource.as_bytes());
        field(&mut hasher, self.outcome.as_bytes());
        field(&mut hasher, serde_json::to_string(&self.event_data).unwrap().as_bytes());
        field(&mut hasher, self.doctrine.as_bytes());

        format!("{:x}", hasher.finalize())
    }

    /// Verify this record's integrity (backward-compatible v1 + framed v2, fail-closed otherwise)
    pub fn verify(&self) -> bool {
        match self.hash_version {
            1 => self.hash == self.compute_hash_v1(),
            2 => self.hash == self.compute_hash_v2(),
            _ => false,
        }
    }
}

/// Verify the hashed record fields, sequential index and link at this position.
/// Hash framing is kept compatible with historical versions; this is not a
/// signature or an independently anchored proof of completeness.
pub(crate) fn record_matches_position(records: &[AuditRecord], index: usize) -> bool {
    let record = &records[index];
    record.verify()
        && record.index == index as u64
        && if index == 0 {
            record.previous_hash == "genesis"
        } else {
            record.previous_hash == records[index - 1].hash
        }
}

pub(crate) fn verify_records(records: &[AuditRecord]) -> bool {
    (0..records.len()).all(|i| record_matches_position(records, i))
}

/// Append-only audit log that maintains chain integrity
pub struct AuditLog {
    records: Vec<AuditRecord>,
    last_hash: String,
}

impl AuditLog {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            last_hash: "genesis".to_string(),
        }
    }

    /// Append a new record to the chain
    /// This is the ONLY way to add records - no deletion, no modification
    pub fn append(
        &mut self,
        actor: String,
        action: String,
        resource: String,
        outcome: String,
        event_data: serde_json::Value,
        doctrine: String,
    ) -> AuditRecord {
        let index = self.records.len() as u64;
        let record = AuditRecord::new(
            index,
            self.last_hash.clone(),
            actor,
            action,
            resource,
            outcome,
            event_data,
            doctrine,
        );

        // Verify chain integrity before appending
        if !self.verify_chain() {
            panic!("Audit chain integrity violated - cannot append");
        }

        self.last_hash = record.hash.clone();
        self.records.push(record.clone());
        record
    }

    /// Verify entire chain integrity
    pub fn verify_chain(&self) -> bool {
        verify_records(&self.records)
    }

    /// Get all records (immutable view)
    pub fn all_records(&self) -> &[AuditRecord] {
        &self.records
    }

    /// Get records for a specific doctrine
    pub fn by_doctrine(&self, doctrine: &str) -> Vec<&AuditRecord> {
        self.records
            .iter()
            .filter(|r| r.doctrine == doctrine)
            .collect()
    }

    /// Export for evidence bundle (doctrine-agnostic)
    pub fn export_evidence(&self) -> Vec<&AuditRecord> {
        self.records.iter().collect()
    }
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log3() -> AuditLog {
        let mut l = AuditLog::new();
        for i in 0..3 {
            l.append("alice".into(), "read".into(), format!("r{i}"), "success".into(), json!({"i": i}), "velocity_systems".into());
        }
        l
    }

    #[test]
    fn positive_chain_verifies() {
        let l = log3();
        assert!(l.verify_chain());
        assert_eq!(l.all_records()[0].previous_hash, "genesis");
        assert_eq!(l.all_records()[1].previous_hash, l.all_records()[0].hash);
    }

    #[test]
    fn negative_tampered_field_detected() {
        let mut l = log3();
        l.records[1].outcome = "denied".into();
        assert!(!l.verify_chain());
    }

    #[test]
    fn negative_broken_link_detected() {
        let mut l = log3();
        l.records[2].previous_hash = "forged".into();
        l.records[2].hash = l.records[2].compute_hash_v2();
        assert!(!l.verify_chain());
    }

    #[test]
    fn negative_field_boundary_shift_changes_hash() {
        let a = AuditRecord::new(0, "genesis".into(), "ab".into(), "c".into(), "r".into(), "ok".into(), json!({}), "d".into());
        let mut b = a.clone();
        b.actor = "a".into();
        b.action = "bc".into();
        assert!(!b.verify(), "re-splitting adjacent fields must invalidate the hash");
    }

    #[test]
    fn legacy_v1_json_without_hash_version_verifies_valid() {
        let mut raw = json!({
            "index": 0,
            "previous_hash": "genesis",
            "hash": "",
            "timestamp": 1733500000000u128,
            "actor": "alice",
            "action": "read",
            "resource": "r0",
            "outcome": "success",
            "event_data": {"i": 0},
            "doctrine": "velocity_systems",
            "surfaced": false
        });
        let mut rec: AuditRecord = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(rec.hash_version, 1);
        let v1_hash = rec.compute_hash_v1();
        raw["hash"] = json!(v1_hash);
        rec = serde_json::from_value(raw).unwrap();
        assert!(rec.verify(), "legacy v1 record without hash_version must still verify");
    }

    #[test]
    fn v2_new_record_sets_version_2_and_verifies() {
        let rec = AuditRecord::new(0, "genesis".into(), "alice".into(), "read".into(), "r0".into(), "success".into(), json!({"i": 0}), "velocity_systems".into());
        assert_eq!(rec.hash_version, 2);
        assert!(rec.verify());
        assert_ne!(rec.compute_hash_v1(), rec.compute_hash_v2());
    }

    #[test]
    fn tampered_v1_record_fails_closed() {
        let mut rec = AuditRecord::new(0, "genesis".into(), "alice".into(), "read".into(), "r0".into(), "success".into(), json!({}), "velocity_systems".into());
        rec.hash_version = 1;
        rec.hash = rec.compute_hash_v1();
        assert!(rec.verify());
        rec.outcome = "denied".into();
        assert!(!rec.verify());
    }

    #[test]
    fn unknown_hash_version_fails_closed() {
        let mut rec = AuditRecord::new(0, "genesis".into(), "alice".into(), "read".into(), "r0".into(), "success".into(), json!({}), "velocity_systems".into());
        rec.hash_version = 99;
        assert!(!rec.verify());
    }
}
