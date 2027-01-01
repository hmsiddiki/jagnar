//! PLAN-MULTI-RELAY 7a: the phone reads Jagnar's public relay list as the desktop does.

#[test]
fn the_phone_checks_the_public_relay_list_with_the_desktops_key_and_address() {
    assert_eq!(
        jagnar_phone::roads::PUBLIC_KEY,
        jagnar_lib::knowledge::PUBLIC_KEY
    );
    assert_eq!(
        jagnar_phone::roads::PUBLIC_URL,
        jagnar_lib::knowledge_pack::DEFAULT_URL
    );
}
