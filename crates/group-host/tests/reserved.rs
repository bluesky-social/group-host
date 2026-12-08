//! Addresses no new group may take, as the operator names them.

mod common;

use common::groups::*;
use common::spaces::RIDERS;
use common::start;
use serde_json::json;

#[tokio::test]
async fn refuses_a_new_group_an_address_the_operator_holds_back() {
    let h = start(&[("RESERVED_ADDRESSES", "WWW, pds")], false).await;
    let [alice, ..] = people(&h).await;
    let lxm = format!("{INTERNAL}.createGroup");
    let check = format!("{INTERNAL}.checkAddress");
    for handle in ["www.groups.test", "Pds.groups.test"] {
        let body = json!({"handle": handle, "displayName": "Group"});
        let (status, said) = post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await;
        assert_eq!((status, said["error"].as_str()), (400, Some("HandleTaken")));
        assert!(
            said["message"].as_str().unwrap().contains("reserved"),
            "{said}"
        );
        let (_, said) = get(&h, &check, &format!("address={handle}"), &[]).await;
        assert_eq!(said["available"], false, "{handle}");
    }
    // Any other address is as before, and so is one not under the domain.
    let (_, said) = get(&h, &check, "address=mail.groups.test", &[]).await;
    assert_eq!(said["available"], true);
    let body = json!({"handle": RIDERS, "displayName": "Riders"});
    assert_eq!(
        post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await.0,
        200
    );
    let body = json!({"handle": "www.example.com", "displayName": "Group"});
    let (_, said) = post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await;
    assert_eq!(said["error"], "InvalidHandle");
}

#[tokio::test]
async fn holds_back_nothing_unless_told() {
    let h = start(&[], false).await;
    for label in ["www", "pds", "ab"] {
        assert!(!h.host.reserved(label), "{label}");
    }
    let check = format!("{INTERNAL}.checkAddress");
    let (_, said) = get(&h, &check, "address=www.groups.test", &[]).await;
    assert_eq!(said["available"], true);
}
