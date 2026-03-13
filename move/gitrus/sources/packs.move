module gitrus::packs;

// === Imports ===

use gitrus::repository::{Self, Repository};

// === Errors ===

const ENotOwner: u64 = 0;

// === Public Functions ===

/// Registers a new pack in the repository. Only the owner can register packs.
/// The pack is assigned the next sequence number automatically.
public fun register_pack(
    repo: &mut Repository,
    pack_blob_id: u256,
    idx_blob_id: u256,
    num_objects: u64,
    ctx: &TxContext,
) {
    assert!(repository::get_owner(repo) == ctx.sender(), ENotOwner);
    repository::add_pack(repo, pack_blob_id, idx_blob_id, num_objects);
}

/// Updates the manifest blob ID for the repository. Only the owner can update it.
public fun update_manifest(
    repo: &mut Repository,
    manifest_blob_id: u256,
    ctx: &TxContext,
) {
    assert!(repository::get_owner(repo) == ctx.sender(), ENotOwner);
    repository::set_manifest_blob_id(repo, manifest_blob_id);
}

// === Test Functions ===

#[test_only]
use sui::test_scenario;

#[test]
fun test_register_pack() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    // Create the repo
    {
        repository::create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    // Register packs and verify sequence numbers
    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();

        assert!(repo.pack_count() == 0);

        register_pack(
            &mut repo,
            1000u256,
            2000u256,
            50,
            scenario.ctx(),
        );
        assert!(repo.pack_count() == 1);

        // Verify the first pack
        let pack0 = repo.borrow_pack(0);
        assert!(pack0.pack_blob_id() == 1000u256);
        assert!(pack0.idx_blob_id() == 2000u256);
        assert!(pack0.pack_num_objects() == 50);

        // Register a second pack
        register_pack(
            &mut repo,
            3000u256,
            4000u256,
            100,
            scenario.ctx(),
        );
        assert!(repo.pack_count() == 2);

        // Verify the second pack
        let pack1 = repo.borrow_pack(1);
        assert!(pack1.pack_blob_id() == 3000u256);
        assert!(pack1.idx_blob_id() == 4000u256);
        assert!(pack1.pack_num_objects() == 100);

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_update_manifest() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        repository::create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();

        // Initially no manifest
        assert!(repo.manifest_blob_id().is_none());

        // Set manifest
        update_manifest(&mut repo, 9999u256, scenario.ctx());
        assert!(repo.manifest_blob_id().is_some());
        assert!(*repo.manifest_blob_id().borrow() == 9999u256);

        // Update manifest again
        update_manifest(&mut repo, 8888u256, scenario.ctx());
        assert!(*repo.manifest_blob_id().borrow() == 8888u256);

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
#[expected_failure(abort_code = ENotOwner)]
fun test_register_pack_not_owner() {
    let owner = @0xA;
    let not_owner = @0xB;
    let mut scenario = test_scenario::begin(owner);

    {
        repository::create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(not_owner);
    {
        let mut repo = scenario.take_from_address<Repository>(owner);

        register_pack(
            &mut repo,
            1000u256,
            2000u256,
            50,
            scenario.ctx(),
        );

        test_scenario::return_to_address(owner, repo);
    };

    scenario.end();
}
