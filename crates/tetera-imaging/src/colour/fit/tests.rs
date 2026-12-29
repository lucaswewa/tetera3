//! The least squares: the solver; the linear fit; the CCM on synthetic patches. Ported from
//! Tetera's `fit/tests.rs`, its similarity's and its root-polynomial fit's left out.

use super::*;

#[test]
fn the_solver_solves_and_refuses_what_it_cant() {
    let a = vec![
        vec![0.0, 2.0, 1.0],
        vec![1.0, 1.0, 0.0],
        vec![3.0, 0.0, 1.0],
    ];
    // x = (1, 2, 3): 0 + 4 + 3, 1 + 2, 3 + 3.
    let x = solve(a, vec![7.0, 3.0, 6.0]).unwrap();
    for (got, want) in x.iter().zip([1.0, 2.0, 3.0]) {
        assert!((got - want).abs() < 1e-12, "{x:?}");
    }
    let singular = vec![vec![1.0, 2.0], vec![2.0, 4.0]];
    assert!(solve(singular, vec![1.0, 2.0]).is_err());
    assert!(
        solve(vec![vec![0.0; 2]; 2], vec![0.0; 2]).is_err(),
        "nothing"
    );
    assert!(
        solve(vec![vec![1.0, 0.0]], vec![1.0, 0.0]).is_err(),
        "not square"
    );
    assert!(solve(vec![vec![f64::NAN]], vec![1.0]).is_err());
}

#[test]
fn a_linear_fit_recovers_its_map_and_takes_the_least_squares() {
    // y = M x, M 2 × 3, from five inputs.
    let m = [[1.0, -2.0, 0.5], [0.25, 3.0, -1.0]];
    let xs: Vec<Vec<f64>> = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 2.0, 3.0],
        [-1.0, 0.5, 2.0],
    ]
    .iter()
    .map(|x| x.to_vec())
    .collect();
    let ys: Vec<Vec<f64>> = xs
        .iter()
        .map(|x| {
            m.iter()
                .map(|r| r.iter().zip(x).map(|(a, b)| a * b).sum())
                .collect()
        })
        .collect();
    let fitted = linear_fit(&xs, &ys).unwrap();
    for (r, row) in fitted.iter().enumerate() {
        for (k, v) in row.iter().enumerate() {
            assert!((v - m[r][k]).abs() < 1e-12, "{fitted:?}");
        }
    }
    // One unknown, three measurements: their mean.
    let mean = linear_fit(
        &[vec![1.0], vec![1.0], vec![1.0]],
        &[vec![1.0], vec![2.0], vec![6.0]],
    )
    .unwrap();
    assert!((mean[0][0] - 3.0).abs() < 1e-12);
    assert!(linear_fit(&[], &[]).is_err());
    assert!(
        linear_fit(&[vec![1.0]], &[vec![1.0], vec![2.0]]).is_err(),
        "unpaired"
    );
    assert!(
        linear_fit(&[vec![1.0], vec![1.0, 2.0]], &[vec![1.0], vec![2.0]]).is_err(),
        "two sizes"
    );
    assert!(
        linear_fit(&[vec![1.0, 0.0]], &[vec![1.0]]).is_err(),
        "too few"
    );
}

/// Colours as a camera sees the references: through `m`.
fn seen(m: &[[f64; 3]; 3], references: &[[f64; 3]]) -> Vec<[f64; 3]> {
    references.iter().map(|t| apply(m, *t)).collect()
}

fn references() -> Vec<[f64; 3]> {
    (0..24)
        .map(|k| {
            let v = |s: u32| 0.05 + 0.9 * f64::from((k * s + 7) % 24) / 23.0;
            [v(5), v(11), v(17)]
        })
        .collect()
}

#[test]
fn the_ccm_undoes_a_linear_camera() {
    let camera = [[0.82, 0.15, 0.03], [0.08, 0.84, 0.08], [0.03, 0.17, 0.80]];
    let t = references();
    let n = seen(&camera, &t);
    let m = ccm(&n, &t).unwrap();
    for (c, r) in n.iter().zip(&t) {
        let back = apply(&m, *c);
        for k in 0..3 {
            assert!((back[k] - r[k]).abs() < 1e-9, "{back:?} {r:?}");
        }
    }
    assert!(ccm(&n[..2], &t[..2]).is_err(), "two patches fix no matrix");
}
