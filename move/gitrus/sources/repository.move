module gitrus::repository;

// === Imports ===

use std::string::String;
use sui::table::{Self, Table};

// === Errors ===

const ENotOwner: u64 = 0;
const ERefAlreadyExists: u64 = 1;
const ERefNotFound: u64 = 2;
const ECASMismatch: u64 = 3;
const ERefsNotEmpty: u64 = 4;
const EPacksNotEmpty: u64 = 5;

// === Structs ===

/// Represents a git reference entry pointing to a commit object
public struct RefEntry has store, drop, copy {
    // 20-byte SHA-1 object ID
    oid: vector<u8>,
    // Walrus blob ID of the pack containing this commit
    commit_blob_id: u256,
}

/// Represents a reference to a git packfile stored on Walrus
public struct PackRef has store, drop, copy {
    pack_blob_id: u256,
    idx_blob_id: u256,
    num_objects: u64,
}

/// Represents a git repository stored on Sui + Walrus
public struct Repository has key, store {
    id: UID,
    name: String,
    owner: address,
    default_branch: String,
    refs: Table<String, RefEntry>,
    packs: Table<u64, PackRef>,
    pack_count: u64,
    manifest_blob_id: Option<u256>,
}

// === Public Functions ===

/// Creates a new Repository object and transfers it to the sender
public fun create_repo(
    name: String,
    default_branch: String,
    ctx: &mut TxContext,
) {
    let repo = Repository {
        id: object::new(ctx),
        name,
        owner: ctx.sender(),
        default_branch,
        refs: table::new(ctx),
        packs: table::new(ctx),
        pack_count: 0,
        manifest_blob_id: option::none(),
    };
    transfer::transfer(repo, ctx.sender());
}

/// Deletes a repository. Only the owner can delete it.
/// Both refs and packs tables must be empty before deletion.
public fun delete_repo(repo: Repository, ctx: &TxContext) {
    assert!(repo.owner == ctx.sender(), ENotOwner);
    assert!(repo.refs.is_empty(), ERefsNotEmpty);
    assert!(repo.packs.is_empty(), EPacksNotEmpty);

    let Repository {
        id,
        name: _,
        owner: _,
        default_branch: _,
        refs,
        packs,
        pack_count: _,
        manifest_blob_id: _,
    } = repo;

    table::destroy_empty(refs);
    table::destroy_empty(packs);
    object::delete(id);
}

/// Adds a new ref to the repository. Only the owner can add refs.
/// Aborts if the ref already exists.
public fun add_ref(
    repo: &mut Repository,
    ref_name: String,
    oid: vector<u8>,
    commit_blob_id: u256,
    ctx: &TxContext,
) {
    assert!(repo.owner == ctx.sender(), ENotOwner);
    assert!(!repo.refs.contains(ref_name), ERefAlreadyExists);

    repo.refs.add(ref_name, RefEntry { oid, commit_blob_id });
}

/// Updates a ref using compare-and-swap (CAS). Only the owner can update refs.
/// Aborts if current oid does not match old_oid.
public fun update_ref(
    repo: &mut Repository,
    ref_name: String,
    old_oid: vector<u8>,
    new_oid: vector<u8>,
    new_commit_blob_id: u256,
    ctx: &TxContext,
) {
    assert!(repo.owner == ctx.sender(), ENotOwner);
    assert!(repo.refs.contains(ref_name), ERefNotFound);

    let entry = repo.refs.borrow_mut(ref_name);
    assert!(entry.oid == old_oid, ECASMismatch);
    entry.oid = new_oid;
    entry.commit_blob_id = new_commit_blob_id;
}

/// Force-updates a ref without CAS check. Only the owner can force-update refs.
public fun force_update_ref(
    repo: &mut Repository,
    ref_name: String,
    new_oid: vector<u8>,
    new_commit_blob_id: u256,
    ctx: &TxContext,
) {
    assert!(repo.owner == ctx.sender(), ENotOwner);
    assert!(repo.refs.contains(ref_name), ERefNotFound);

    let entry = repo.refs.borrow_mut(ref_name);
    entry.oid = new_oid;
    entry.commit_blob_id = new_commit_blob_id;
}

/// Deletes a ref from the repository. Only the owner can delete refs.
public fun delete_ref(
    repo: &mut Repository,
    ref_name: String,
    ctx: &TxContext,
) {
    assert!(repo.owner == ctx.sender(), ENotOwner);
    assert!(repo.refs.contains(ref_name), ERefNotFound);

    repo.refs.remove(ref_name);
}

// === View Functions ===

/// Returns the repository name
public fun name(repo: &Repository): &String {
    &repo.name
}

/// Returns the repository owner
public fun owner(repo: &Repository): address {
    repo.owner
}

/// Returns the default branch name
public fun default_branch(repo: &Repository): &String {
    &repo.default_branch
}

/// Returns the pack count
public fun pack_count(repo: &Repository): u64 {
    repo.pack_count
}

/// Returns the manifest blob ID
public fun manifest_blob_id(repo: &Repository): &Option<u256> {
    &repo.manifest_blob_id
}

/// Checks if a ref exists
public fun has_ref(repo: &Repository, ref_name: String): bool {
    repo.refs.contains(ref_name)
}

/// Borrows a ref entry immutably
public fun borrow_ref(repo: &Repository, ref_name: String): &RefEntry {
    repo.refs.borrow(ref_name)
}

/// Returns the oid of a ref entry
public fun ref_oid(entry: &RefEntry): &vector<u8> {
    &entry.oid
}

/// Returns the commit blob ID of a ref entry
public fun ref_commit_blob_id(entry: &RefEntry): u256 {
    entry.commit_blob_id
}

/// Returns a reference to the packs table
public fun packs_is_empty(repo: &Repository): bool {
    repo.packs.is_empty()
}

/// Borrows a pack ref immutably
public fun borrow_pack(repo: &Repository, idx: u64): &PackRef {
    repo.packs.borrow(idx)
}

/// Returns the pack blob ID
public fun pack_blob_id(pack: &PackRef): u256 {
    pack.pack_blob_id
}

/// Returns the idx blob ID
public fun idx_blob_id(pack: &PackRef): u256 {
    pack.idx_blob_id
}

/// Returns the number of objects in a pack
public fun pack_num_objects(pack: &PackRef): u64 {
    pack.num_objects
}

// === Package Functions ===

/// Adds a pack to the repository (used by packs module)
public(package) fun add_pack(
    repo: &mut Repository,
    pack_blob_id: u256,
    idx_blob_id: u256,
    num_objects: u64,
) {
    let seq = repo.pack_count;
    repo.packs.add(seq, PackRef { pack_blob_id, idx_blob_id, num_objects });
    repo.pack_count = seq + 1;
}

/// Updates the manifest blob ID (used by packs module)
public(package) fun set_manifest_blob_id(
    repo: &mut Repository,
    manifest_blob_id: u256,
) {
    repo.manifest_blob_id = option::some(manifest_blob_id);
}

/// Returns the owner address (used by packs module for authorization)
public(package) fun get_owner(repo: &Repository): address {
    repo.owner
}

// === Test Functions ===

#[test_only]
use sui::test_scenario;

#[test]
fun test_create_repo() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    // Create the repo
    {
        let ctx = scenario.ctx();
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            ctx,
        );
    };

    // Verify the repo fields
    scenario.next_tx(owner);
    {
        let repo = scenario.take_from_sender<Repository>();
        assert!(repo.name() == &b"my-repo".to_string());
        assert!(repo.owner() == owner);
        assert!(repo.default_branch() == &b"refs/heads/main".to_string());
        assert!(repo.pack_count() == 0);
        assert!(repo.manifest_blob_id().is_none());
        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_add_ref_and_read() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    // Create the repo
    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    // Add a ref
    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid = b"01234567890123456789"; // 20 bytes
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid,
            42u256,
            scenario.ctx(),
        );

        // Verify the ref exists and has correct values
        assert!(repo.has_ref(b"refs/heads/main".to_string()));
        let entry = repo.borrow_ref(b"refs/heads/main".to_string());
        assert!(entry.ref_oid() == &b"01234567890123456789");
        assert!(entry.ref_commit_blob_id() == 42u256);

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_update_ref_correct_old_oid() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid1 = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid1,
            100u256,
            scenario.ctx(),
        );

        let oid2 = b"abcdefghijklmnopqrst";
        update_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid1,
            oid2,
            200u256,
            scenario.ctx(),
        );

        let entry = repo.borrow_ref(b"refs/heads/main".to_string());
        assert!(entry.ref_oid() == &b"abcdefghijklmnopqrst");
        assert!(entry.ref_commit_blob_id() == 200u256);

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
#[expected_failure(abort_code = ECASMismatch)]
fun test_update_ref_wrong_old_oid() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid1 = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid1,
            100u256,
            scenario.ctx(),
        );

        let wrong_old_oid = b"xxxxxxxxxxxxxxxxyyyy";
        let oid2 = b"abcdefghijklmnopqrst";
        update_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            wrong_old_oid,
            oid2,
            200u256,
            scenario.ctx(),
        );

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_force_update_ref() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid1 = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid1,
            100u256,
            scenario.ctx(),
        );

        // Force update without matching old oid
        let oid2 = b"abcdefghijklmnopqrst";
        force_update_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid2,
            300u256,
            scenario.ctx(),
        );

        let entry = repo.borrow_ref(b"refs/heads/main".to_string());
        assert!(entry.ref_oid() == &b"abcdefghijklmnopqrst");
        assert!(entry.ref_commit_blob_id() == 300u256);

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_delete_ref() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid,
            100u256,
            scenario.ctx(),
        );

        assert!(repo.has_ref(b"refs/heads/main".to_string()));

        delete_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );

        assert!(!repo.has_ref(b"refs/heads/main".to_string()));

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
fun test_delete_repo() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let repo = scenario.take_from_sender<Repository>();
        delete_repo(repo, scenario.ctx());
    };

    scenario.end();
}

#[test]
#[expected_failure(abort_code = ERefAlreadyExists)]
fun test_add_duplicate_ref() {
    let owner = @0xA;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(owner);
    {
        let mut repo = scenario.take_from_sender<Repository>();
        let oid = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid,
            100u256,
            scenario.ctx(),
        );
        // Adding the same ref again should fail
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid,
            200u256,
            scenario.ctx(),
        );

        scenario.return_to_sender(repo);
    };

    scenario.end();
}

#[test]
#[expected_failure(abort_code = ENotOwner)]
fun test_add_ref_not_owner() {
    let owner = @0xA;
    let not_owner = @0xB;
    let mut scenario = test_scenario::begin(owner);

    {
        create_repo(
            b"my-repo".to_string(),
            b"refs/heads/main".to_string(),
            scenario.ctx(),
        );
    };

    scenario.next_tx(not_owner);
    {
        let mut repo = scenario.take_from_address<Repository>(owner);
        let oid = b"01234567890123456789";
        add_ref(
            &mut repo,
            b"refs/heads/main".to_string(),
            oid,
            100u256,
            scenario.ctx(),
        );

        test_scenario::return_to_address(owner, repo);
    };

    scenario.end();
}
