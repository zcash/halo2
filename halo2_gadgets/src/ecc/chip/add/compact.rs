//! Complete homogeneous addition for Pallas.

use ff::Field;
use group::{Curve, CurveAffine as _};
use halo2_proofs::{
    circuit::Region,
    plonk::{Advice, Assigned, Column, ConstraintSystem, Error, Expression, Selector},
    poly::Rotation,
};
use pasta_curves::{arithmetic::CurveAffine, pallas, pallas::Base as Fp};

use super::EccPoint;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CompactAddition {
    pub(super) enabled: Selector,
    p: [Column<Advice>; 2],
    qr: [Column<Advice>; 2],
    identity: [Column<Advice>; 3],
}

impl CompactAddition {
    pub(super) fn configure(
        meta: &mut ConstraintSystem<Fp>,
        p: [Column<Advice>; 2],
        qr: [Column<Advice>; 2],
        identity: [Column<Advice>; 3],
    ) -> Self {
        for column in p.into_iter().chain(qr) {
            meta.enable_equality(column);
        }
        let enabled = meta.selector();
        meta.create_gate("complete Pallas addition", |meta| {
            let q = meta.query_selector(enabled);
            let [px, py] = p.map(|column| meta.query_advice(column, Rotation::cur()));
            let [qx, qy] = qr.map(|column| meta.query_advice(column, Rotation::cur()));
            let [rx, ry] = qr.map(|column| meta.query_advice(column, Rotation::next()));
            let [p_identity, q_identity, r_identity] =
                identity.map(|column| meta.query_advice(column, Rotation::cur()));
            let one = Expression::Constant(Fp::ONE);
            let p_finite = one.clone() - p_identity.clone();
            let q_finite = one.clone() - q_identity.clone();
            let r_finite = one - r_identity.clone();
            let b = pallas::Affine::b();

            // On-curve inputs map to (x:y:1), and (0, 0) maps to (0:1:0).
            let p_curve =
                py.clone().square() - px.clone().square() * px.clone() - p_finite.clone() * b;
            let q_curve =
                qy.clone().square() - qx.clone().square() * qx.clone() - q_finite.clone() * b;
            let py_h = py.clone() + p_identity.clone();
            let qy_h = qy.clone() + q_identity.clone();

            // Renes, Costello, Batina, Algorithm 7 (a = 0). Evaluate the
            // homogeneous formula in the gate without witnessing its products.
            let xx = px.clone() * qx.clone();
            let yy = py_h.clone() * qy_h.clone();
            let zz_b3 = p_finite.clone() * q_finite.clone() * (b * Fp::from(3));
            let xy = px.clone() * qy_h.clone() + qx.clone() * py_h.clone();
            let xz = px.clone() * q_finite.clone() + qx.clone() * p_finite.clone();
            let yz = py_h * q_finite.clone() + qy_h * p_finite.clone();
            let yy_minus = yy.clone() - zz_b3.clone();
            let yy_plus = yy + zz_b3;
            let xz_b3 = xz * (b * Fp::from(3));
            let xx_3 = xx * Fp::from(3);
            let x = xy.clone() * yy_minus.clone() - yz.clone() * xz_b3.clone();
            let y = yy_plus.clone() * yy_minus + xx_3.clone() * xz_b3;
            let z = yz * yy_plus + xx_3 * xy;

            // The formula produces a nonzero triple. At infinity, Z = X = 0
            // and Y != 0, so the second equality forces the identity flag.
            [
                p_identity.clone() * p_finite,
                p_identity.clone() * px,
                p_identity * py,
                p_curve,
                q_identity.clone() * q_finite,
                q_identity.clone() * qx,
                q_identity * qy,
                q_curve,
                r_identity.clone() * r_finite.clone(),
                r_identity.clone() * rx.clone(),
                r_identity.clone() * ry.clone(),
                r_identity * z.clone(),
                x - rx * z.clone(),
                r_finite * y - ry * z,
            ]
            .map(|constraint| q.clone() * constraint)
        });
        Self {
            enabled,
            p,
            qr,
            identity,
        }
    }

    pub(super) fn assign(
        &self,
        p: &EccPoint,
        q: &EccPoint,
        offset: usize,
        region: &mut Region<'_, Fp>,
    ) -> Result<EccPoint, Error> {
        self.enabled.enable(region, offset)?;
        for (point, columns) in [(p, self.p), (q, self.qr)] {
            point.x.copy_advice(|| "x", region, columns[0], offset)?;
            point.y.copy_advice(|| "y", region, columns[1], offset)?;
        }
        let p = p.point();
        let q = q.point();
        let r = p
            .zip(q)
            .map(|(p, q)| (pallas::Point::from(p) + q).to_affine());
        for (point, column) in [p, q, r].into_iter().zip(self.identity) {
            region.assign_advice(
                || "identity indicator",
                column,
                offset,
                || point.map(|point| Fp::from(u64::from(bool::from(point.is_identity())))),
            )?;
        }
        let coordinates = r.map(|r| {
            let coordinates: Option<pasta_curves::arithmetic::Coordinates<pallas::Affine>> =
                r.coordinates().into();
            coordinates.map_or([Fp::ZERO; 2], |coords| [*coords.x(), *coords.y()])
        });
        let x = region.assign_advice(
            || "sum x",
            self.qr[0],
            offset + 1,
            || coordinates.map(|coordinates| Assigned::from(coordinates[0])),
        )?;
        let y = region.assign_advice(
            || "sum y",
            self.qr[1],
            offset + 1,
            || coordinates.map(|coordinates| Assigned::from(coordinates[1])),
        )?;
        Ok(EccPoint::from_coordinates_unchecked(x, y))
    }
}
