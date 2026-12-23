//! A preview session on the laptop's CUDA device, with `TETERA_CUDA=1`: its plans keep
//! within a VRAM budget of its own, given back when it ends, and with too little left to
//! reserve, it makes its previews on the CPU.

mod common;

use common::{Rig, engine, keep, ms};
use std::sync::Arc;
use tetera_acquire::{PreviewParams, SESSION_VRAM};
use tetera_compute::VramBudgets;
use tetera_compute::budget::AccountReport;
use tetera_node_api::Gpu;

/// The preview sessions' accounts.
fn sessions(budgets: &VramBudgets) -> Vec<AccountReport> {
    (budgets.accounts().into_iter())
        .filter(|a| a.user.starts_with("preview session"))
        .collect()
}

#[test]
fn a_session_keeps_within_a_budget_of_its_own_and_gives_it_back() {
    let cuda = tetera_compute::cuda_or_skip!();
    let budgets = cuda.budgets().clone();
    let gpu: Arc<dyn Gpu> = Arc::new(cuda);
    let rig = Rig::on(engine(Some(gpu)), 1_000.0, Some(37));
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    let mine = sessions(&budgets);
    assert_eq!(mine.len(), 1, "{mine:?}");
    assert_eq!(mine[0].limit, SESSION_VRAM);
    rig.run_to(ms(37), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 1, "{:?}", session.last_error());
    assert!(session.stats().on_gpu, "its node ran on the GPU");
    session.stop();
    assert_eq!(sessions(&budgets), [], "given back");

    // With too little left, the next session makes its previews on the CPU.
    let left = budgets.capacity() - budgets.reserved();
    let hog = budgets.reserve("test hog", left).unwrap();
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    assert_eq!(sessions(&budgets), []);
    rig.run_to(ms(74), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 1, "{:?}", session.last_error());
    assert!(!session.stats().on_gpu);
    session.stop();
    drop(hog);
}
