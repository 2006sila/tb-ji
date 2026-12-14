//! Compare decoded premultiplied BGRA frames in the same foot-relative space.
use crate::{
    motion::{ActionOptions, Source},
    video::Frame,
};

pub(crate) fn aligned(
    a: (&Source, &ActionOptions),
    b: (&Source, &ActionOptions),
    mirrored: bool,
    base: u32,
) -> bool {
    let transform = |(source, options): (&Source, &ActionOptions)| {
        let size = (base * u32::from(options.scale) + 50) / 100;
        let foot = options.anchor(source, size);
        (size, foot.x, foot.y, mirrored && !options.no_mirror)
    };
    transform(a) == transform(b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Join {
    Match,
    Soft,
    Outline,
    Detail,
    Color,
    Unknown,
}

impl Join {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Match => "吻合，直切",
            Self::Soft => "可短过渡",
            Self::Outline => "轮廓不同，直切",
            Self::Detail => "细节错位，直切",
            Self::Color => "检查色差",
            Self::Unknown => "无法判断",
        }
    }
}

pub(crate) fn compare(a: &Frame, b: &Frame) -> Join {
    if a.canvas != b.canvas {
        return Join::Unknown;
    }
    // Sample a bounded grid. Count silhouette changes against the visible union,
    // and compare color only inside the opaque overlap, never the background.
    let step = a.canvas.div_ceil(192) as usize;
    let stride = a.canvas as usize * 4;
    let (mut outline, mut overlap, mut opaque, mut changed, mut error) = (0, 0, 0, 0, 0);
    for (left, right) in a
        .pixels
        .chunks_exact(stride)
        .zip(b.pixels.chunks_exact(stride))
        .step_by(step)
    {
        for (p, q) in left
            .chunks_exact(4)
            .zip(right.chunks_exact(4))
            .step_by(step)
        {
            if (p[3] >= 128) != (q[3] >= 128) {
                outline += 1;
            } else if p[3] >= 128 {
                overlap += 1;
                if p[3].min(q[3]) >= 240 {
                    let delta = (0..3).map(|i| u32::from(p[i].abs_diff(q[i]))).sum::<u32>();
                    error += delta;
                    changed += u32::from(delta > 3 * 40);
                    opaque += 1;
                }
            }
        }
    }
    // The built-in sleep loop has ~0.5% silhouette change. Pose changes
    // and a shifted face/prop must not be hidden by a low whole-frame mean.
    if opaque < 64 {
        Join::Unknown
    } else if outline * 100 > (overlap + outline) * 2 {
        Join::Outline
    } else if changed * 100 > opaque && changed * 2 < opaque {
        Join::Detail
    } else if error > opaque * 3 * 10 {
        Join::Color
    } else if error <= opaque * 3 * 2 {
        Join::Match
    } else {
        Join::Soft
    }
}

/// Use the existing first-frame slot, preserving PTS and the new hit mask.
/// Never copy an old contour, eye or prop into a moving region.
pub(crate) fn soften(a: &Frame, b: &mut Frame) {
    if compare(a, b) != Join::Soft {
        return;
    }
    for (p, q) in a.pixels.chunks_exact(4).zip(b.pixels.chunks_exact_mut(4)) {
        if p[3] == 255 && q[3] == 255 && (0..3).all(|i| p[i].abs_diff(q[i]) <= 32) {
            for i in 0..3 {
                q[i] = ((u16::from(p[i]) + u16::from(q[i]) + 1) >> 1) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn solid(v: u8) -> Frame {
        Frame {
            canvas: 20,
            pixels: [v, v, v, 255].repeat(400),
            pts: 0,
            duration: Duration::from_millis(40),
            total: None,
        }
    }

    #[test]
    fn alignment_respects_custom_feet_scale_and_mirror_exclusion() {
        let source = Source {
            path: "a.webm".into(),
            canvas: [640, 640],
            foot: [320, 616],
        };
        let a = ActionOptions::default();
        let mut b = ActionOptions {
            no_mirror: true,
            ..ActionOptions::default()
        };
        let matches = |options: &ActionOptions, mirror| {
            aligned((&source, &a), (&source, options), mirror, 1024)
        };
        assert!(matches(&b, false));
        assert!(!matches(&b, true));
        b.scale = 105;
        assert!(!matches(&b, false));
        b.scale = 100;
        b.foot = Some([480, 900]);
        assert!(!matches(&b, false));
    }

    #[test]
    fn changed_pose_and_local_detail_stay_sharp() {
        let a = solid(100);
        let mut b = solid(106);
        b.pixels[..80].fill(0);
        assert_eq!(compare(&a, &b), Join::Outline);
        b.pixels[..80].copy_from_slice(&[10, 10, 10, 255].repeat(20));
        assert_eq!(compare(&a, &b), Join::Detail);
        soften(&a, &mut b);
        assert_eq!(b.pixels[100], 106);
        b.pixels.fill(0);
        assert_eq!(compare(&a, &b), Join::Unknown);
    }

    #[test]
    fn small_color_step_preserves_alpha_and_high_contrast_edges() {
        let a = solid(250);
        let mut b = solid(244);
        b.pixels[..8].copy_from_slice(&[0, 0, 0, 0, 10, 10, 10, 255]);
        soften(&a, &mut b);
        assert_eq!(
            &b.pixels[..12],
            &[0, 0, 0, 0, 10, 10, 10, 255, 247, 247, 247, 255]
        );
        assert_eq!(compare(&a, &solid(249)), Join::Match);
        assert_eq!(compare(&a, &solid(210)), Join::Color);
    }
}
