//! The router's port over real UDP and HTTP (ARCHITECTURE.md § The house (The router port)): the
//! small gateway of `tests/it/igd.py`, in a container of `scripts/it-services.sh`, is found by its
//! answer to the search, and holds what moi maps. A real router is not asked. Ignored without
//! `MOI_IT=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use cestmoi::host::{Host, RealHost};
use cestmoi::upnp::{self, Mapping};

#[test]
#[ignore = "needs MOI_IT services (the UPnP gateway of tests/it/igd.py at MOI_IT_IGD)"]
fn a_gateway_on_the_network_is_found_and_keeps_the_one_port_moi_maps() {
    let gateway = std::env::var("MOI_IT_IGD").expect("MOI_IT_IGD");
    let host: Arc<dyn Host> = Arc::new(RealHost::new());
    let router = upnp::find(&host, Some(&gateway)).expect("the gateway answers");
    assert_eq!(router.address, gateway);
    assert_eq!(router.external_address().unwrap(), "203.0.113.7");
    assert_eq!(router.mapping(22).unwrap(), None);
    assert_eq!(router.map(22, "172.30.0.10", 2222, "moi: devbox SSH", 86_400).unwrap(), 86_400);
    let mapped =
        Mapping { client: "172.30.0.10".into(), port: 2222, description: "moi: devbox SSH".into(), lease: 86_400 };
    assert_eq!(router.mapping(22).unwrap(), Some(mapped));
    // a port another machine has is refused by the router, in its words
    let refused = router.map(22, "172.30.0.99", 22, "somebody", 0).unwrap_err();
    assert!(refused.contains("ConflictInMappingEntry"), "{refused}");
    router.unmap(22).unwrap();
    assert_eq!(router.mapping(22).unwrap(), None);
    // one that is not there is no error
    router.unmap(22).unwrap();
}
