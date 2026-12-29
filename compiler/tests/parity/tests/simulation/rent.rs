//! Raw rent units for the recording-mode path, before normalization,
//! pricing, code discounts or the separate cost of writing TTL entries.
use soroban_env_host::{
    e2e_invoke::{extract_rent_changes, LedgerEntryChange},
    fees::LedgerEntryRentChange,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Rent {
    pub(crate) code: Totals,
    pub(crate) persistent: Totals,
    pub(crate) temporary: Totals,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) entries: u64,
    pub(crate) bytes: u64,
    pub(crate) ledger_bytes: u64,
}

impl Totals {
    fn add(&mut self, change: &LedgerEntryRentChange, current: u32) {
        // Mirror soroban-env-host 30.0.1 fees.rs::LedgerEntryRentChange.
        // New and auto-restored entries start paying at the current ledger.
        // Existing entries have already paid through their old expiry,
        // inclusive. Only growth is charged over that prepaid interval.
        let old = change.old_live_until_ledger;
        let new = change.new_live_until_ledger;
        assert!(new >= current, "rent change ends before current ledger");
        let (previous, prepaid) = if change.old_size_bytes == 0 && old == 0 {
            (current.saturating_sub(1), 0)
        } else {
            let remaining = old
                .checked_sub(current)
                .expect("expired entry was not restored");
            (old, remaining.saturating_add(1))
        };
        let extension = new.checked_sub(previous).expect("rent expiry decreased");
        let growth = change.new_size_bytes.saturating_sub(change.old_size_bytes);
        let size = u64::from(change.new_size_bytes);

        // Both factors in each product fit u32. The running sum need not.
        self.ledger_bytes = self
            .ledger_bytes
            .checked_add(size * u64::from(extension))
            .and_then(|n| n.checked_add(u64::from(growth) * u64::from(prepaid)))
            .expect("rent ledger-byte total overflow");
        self.bytes = self
            .bytes
            .checked_add(size)
            .expect("rent byte total overflow");
        self.entries = self
            .entries
            .checked_add(1)
            .expect("rent entry count overflow");
    }
}

pub(super) fn measure(changes: &[LedgerEntryChange], current: u32, success: bool) -> Rent {
    assert!(
        success || changes.is_empty(),
        "failed simulation returned ledger changes"
    );
    let mut rent = Rent::default();
    // The host filters removals and unchanged entries. For read-only TTL
    // extensions it supplies the old size as the unchanged new size.
    for change in extract_rent_changes(changes) {
        let bucket = if change.is_code_entry {
            assert!(change.is_persistent, "contract code must be persistent");
            &mut rent.code
        } else if change.is_persistent {
            &mut rent.persistent
        } else {
            &mut rent.temporary
        };
        bucket.add(&change, current);
    }
    rent
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_env_host::e2e_invoke::LedgerEntryLiveUntilChange;
    use soroban_sdk::xdr::{
        ContractDataDurability::{self, Persistent, Temporary},
        LedgerEntryType::{self, ContractCode, ContractData},
    };

    // Only presence of the new XDR is significant to extract_rent_changes.
    // Sizes come from the host's rent fields, including the code surcharge.
    fn entry(
        kind: LedgerEntryType,
        durability: ContractDataDurability,
        (old_size, old_expiry): (u32, u32),
        (size, expiry): (u32, u32),
    ) -> LedgerEntryChange {
        LedgerEntryChange {
            old_entry_size_bytes_for_rent: old_size,
            new_entry_size_bytes_for_rent: size,
            encoded_new_value: (size != 0).then(Vec::new),
            ttl_change: Some(LedgerEntryLiveUntilChange {
                key_hash: vec![],
                entry_type: kind,
                durability,
                old_live_until_ledger: old_expiry,
                new_live_until_ledger: expiry,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn growth_uses_inclusive_prepaid_interval_and_extension_uses_full_size() {
        let changes = [
            // Six prepaid ledgers at +4 bytes, three new ledgers at 14.
            entry(ContractData, Persistent, (10, 105), (14, 108)),
            // Growth with no extension, including the last prepaid ledger.
            entry(ContractData, Persistent, (8, 100), (11, 100)),
            // Shrinking earns no credit on the old interval.
            entry(ContractData, Temporary, (64, 101), (40, 104)),
        ];
        let rent = measure(&changes, 100, true);
        assert_eq!(
            rent.persistent,
            Totals {
                entries: 2,
                bytes: 25,
                ledger_bytes: 69
            }
        );
        assert_eq!(
            rent.temporary,
            Totals {
                entries: 1,
                bytes: 40,
                ledger_bytes: 120
            }
        );
        assert_eq!(rent.code, Totals::default());
    }

    #[test]
    fn code_extensions_keep_original_size_and_restored_code_pays_from_today() {
        let mut read = entry(ContractCode, Persistent, (500, 112), (0, 115));
        read.read_only = true;
        let restored = entry(ContractCode, Persistent, (0, 0), (800, 101));
        let created = entry(ContractData, Temporary, (0, 0), (72, 100));
        let rent = measure(&[read, restored, created], 100, true);
        assert_eq!(
            rent.code,
            Totals {
                entries: 2,
                bytes: 1300,
                ledger_bytes: 3100
            }
        );
        assert_eq!(
            rent.temporary,
            Totals {
                entries: 1,
                bytes: 72,
                ledger_bytes: 72
            }
        );
        assert_eq!(rent.persistent, Totals::default());
    }

    #[test]
    fn no_rent_for_deletion_unchanged_shrunken_unmetered_or_failed_changes() {
        let changes = [
            entry(ContractData, Persistent, (90, 102), (0, 0)),
            entry(ContractData, Persistent, (90, 102), (90, 102)),
            entry(ContractData, Temporary, (90, 102), (80, 102)),
            LedgerEntryChange::default(),
        ];
        assert_eq!(measure(&changes, 100, true), Rent::default());
        assert_eq!(measure(&[], 100, false), Rent::default());
    }

    #[test]
    fn ledger_boundaries_match_host_and_products_are_wider_than_u32() {
        let created = entry(ContractData, Persistent, (0, 0), (10, 3));
        assert_eq!(measure(&[created], 0, true).persistent.ledger_bytes, 30);
        let last = entry(ContractData, Persistent, (0, 0), (10, u32::MAX));
        assert_eq!(measure(&[last], u32::MAX, true).persistent.ledger_bytes, 10);
        let wide = entry(ContractCode, Persistent, (0, 0), (u32::MAX, u32::MAX));
        assert_eq!(
            measure(&[wide], 1, true).code.ledger_bytes,
            18_446_744_065_119_617_025
        );
    }

    #[test]
    #[should_panic(expected = "rent ledger-byte total overflow")]
    fn aggregate_overflow_fails_instead_of_wrapping() {
        let changes = [u32::MAX, 3].map(|n| entry(ContractData, Persistent, (0, 0), (n, u32::MAX)));
        measure(&changes, 1, true);
    }

    #[test]
    #[should_panic(expected = "rent expiry decreased")]
    fn rejects_a_smaller_expiry_even_when_size_increases() {
        let change = entry(ContractData, Temporary, (12, 105), (13, 104));
        measure(&[change], 100, true);
    }

    #[test]
    #[should_panic(expected = "failed simulation returned ledger changes")]
    fn rejected_simulations_cannot_record_changes() {
        measure(&[LedgerEntryChange::default()], 100, false);
    }

    #[test]
    #[should_panic(expected = "expired entry was not restored")]
    fn expired_entries_must_have_been_rebased_to_new() {
        let change = entry(ContractData, Persistent, (45, 99), (45, 110));
        measure(&[change], 100, true);
    }

    #[test]
    #[should_panic(expected = "rent change ends before current ledger")]
    fn new_entry_cannot_expire_before_creation() {
        let change = entry(ContractData, Temporary, (0, 0), (45, 99));
        measure(&[change], 100, true);
    }

    #[test]
    #[should_panic(expected = "contract code must be persistent")]
    fn temporary_data_cannot_be_classified_as_contract_code() {
        let change = entry(ContractCode, Temporary, (0, 0), (45, 110));
        measure(&[change], 100, true);
    }
}
