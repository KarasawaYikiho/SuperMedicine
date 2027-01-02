//! Shared by the CLI and GUI executables, before settings or windows exist.
//! Only an explicitly dispatched single-use worker lowers its heap budget.
#[global_allocator]
static HEAP: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

pub(super) fn dispatch() -> Option<std::process::ExitCode> {
    supermedicine::app::pdf_preview_worker(&HEAP)
}
