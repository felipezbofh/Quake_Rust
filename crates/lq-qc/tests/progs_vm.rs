use std::path::PathBuf;

use lq_pak::{verify_jam_pack, Vfs};
use lq_qc::{ProgsDat, QcVm, DEFAULT_INSN_BUDGET};

#[test]
fn verifies_and_loads_mc_q30th_progs_dat() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/librequake");
    let jam_zip = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/mc_q30th_jam/mc_q30th_jam.zip");
    assert!(jam_zip.exists(), "mc_q30th_jam.zip missing");

    let (zip_sha, progs_sha) = verify_jam_pack(&jam_zip).expect("verify SHA-256");
    assert_eq!(zip_sha, lq_pak::MC_Q30TH_JAM_SHA256);
    assert!(progs_sha.starts_with(lq_pak::MC_Q30TH_PROGS_PREFIX));

    let vfs = Vfs::open_standard(&base, Some(&jam_zip)).expect("open VFS");
    let raw = vfs.read("progs.dat").expect("read progs.dat");
    let progs = ProgsDat::parse(&raw).expect("parse progs.dat");
    assert!(progs.functions.len() > 200);
    assert!(progs.find_function("worldspawn").is_some());
    assert!(progs.find_function("PutClientInServer").is_some());
    assert!(progs.has_source_file("jamstuff"), "expected jamstuff.qc in progs.dat");

    let mut vm = QcVm::new(progs);
    let ops = vm.call_by_name("worldspawn", DEFAULT_INSN_BUDGET).expect("exec worldspawn safely");
    assert!(ops > 0);
}
