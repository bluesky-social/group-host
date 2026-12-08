//! Addresses no new group may take: the labels under the host's handle
//! domain that its deployment uses for something else (`www`, `pds`,
//! `plc`), named in `RESERVED_ADDRESSES`. A specific DNS record there
//! beats the wildcard that sends the rest to the host, so a group at one
//! would have a handle that never resolves.
//!
//! Only a new address is held to it: a group that has one keeps it.

use crate::Host;

/// Whether `name` is one label of letters, digits and dashes, 63 at
/// most, as a label of a handle is, and as `RESERVED_ADDRESSES` asks of
/// each item.
pub fn is_label(name: &str) -> bool {
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let sized = !name.is_empty() && name.len() <= 63;
    plain && sized && !name.starts_with('-') && !name.ends_with('-')
}

impl Host {
    /// Whether `label` is one of the operator's `RESERVED_ADDRESSES`, in
    /// any case.
    pub fn reserved(&self, label: &str) -> bool {
        let label = label.to_ascii_lowercase();
        self.config.reserved_addresses.contains(&label)
    }

    /// Whether a new group may not have `address`, as its label under the
    /// host's handle domain is reserved. An address not under the domain
    /// is none this holds back.
    pub fn reserved_address(&self, address: &str) -> bool {
        let address = address.to_ascii_lowercase();
        let label = address.strip_suffix(&self.config.handle_domain);
        label.is_some_and(|l| self.reserved(l))
    }
}
