//! What `train` and `infer` show on the desktop: the network's guess over the
//! square and the points, as the kernel drew them when it ran these jobs.
use ai::nn::Progress;
use ui::Training;

pub fn show(view: &mut Training, p: &Progress) {
    p.paint(&mut view.grid, &mut view.points);
    view.step = p.step as u32;
    view.correct = p.correct as u32;
    if view.loss_len < view.loss.len() {
        view.loss[view.loss_len] = (p.loss * 1000.0) as u32;
        view.loss_len += 1;
    }
    let len = core::mem::size_of::<Training>() as u64;
    // SAFETY: the call reads one `Training`.
    unsafe { rt::syscall(rt::call::TRAINING, view as *const Training as u64, len, 0, 0) };
}
