//! Wide-matrix SVD regression test.

use tenorquant_core::{Matrix, Result};

#[test]
fn wide_matrix_svd_converges() -> Result<()> {
    let matrix = Matrix::from_rows(vec![
        vec![1.219367118102041, -1.2431506444130198, -0.01437339680850323],
        vec![
            0.6192597406494464,
            -0.005524328375899248,
            -0.6530863214881906,
        ],
    ])?;
    let decomposition = matrix.svd()?;
    assert_eq!(decomposition.rank, 2);
    Ok(())
}
