pub const PARITY: usize = 6;
pub const CORRECTS: usize = 2;
pub const MAX_WORD: usize = 31;
const PRIMITIVE: u8 = 0b10_0101;

struct Field {
    exp: [u8; 62],
    log: [u8; 32],
}

#[expect(clippy::cast_possible_truncation, reason = "i counts to 30, a u8; a const fn cannot call u8::try_from")]
const fn build() -> Field {
    let (mut exp, mut log) = ([0u8; 62], [0u8; 32]);
    let (mut x, mut i) = (1u8, 0);
    while i < 31 {
        exp[i] = x;
        exp[i + 31] = x;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 32 != 0 {
            x ^= PRIMITIVE;
        }
        i += 1;
    }
    Field { exp, log }
}

const FIELD: Field = build();

fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 { 0 } else { FIELD.exp[usize::from(FIELD.log[a as usize]) + usize::from(FIELD.log[b as usize])] }
}

fn div(a: u8, b: u8) -> u8 {
    if a == 0 { 0 } else { FIELD.exp[usize::from(FIELD.log[a as usize]) + 31 - usize::from(FIELD.log[b as usize])] }
}

fn alpha(power: usize) -> u8 {
    FIELD.exp[power % 31]
}

fn generator() -> [u8; PARITY + 1] {
    let mut g = [0u8; PARITY + 1];
    g[0] = 1;
    for j in 1..=PARITY {
        let root = alpha(j);
        for k in (1..=j).rev() {
            g[k] ^= mul(g[k - 1], root);
        }
    }
    g
}

pub fn parity(data: &[u8]) -> [u8; PARITY] {
    assert!(data.len() + PARITY <= MAX_WORD && data.iter().all(|&d| d < 32), "a GF(32) word holds at most 31 letters");
    let g = generator();
    let mut rest = [0u8; PARITY];
    for &d in data {
        let feedback = d ^ rest[0];
        rest.rotate_left(1);
        rest[PARITY - 1] = 0;
        for k in 0..PARITY {
            rest[k] ^= mul(g[k + 1], feedback);
        }
    }
    rest
}

fn syndromes(word: &[u8]) -> [u8; PARITY] {
    std::array::from_fn(|j| word.iter().fold(0, |s, &c| mul(s, alpha(j + 1)) ^ c))
}

fn evaluate(lowest_first: &[u8], x: u8) -> u8 {
    lowest_first.iter().rev().fold(0, |s, &c| mul(s, x) ^ c)
}

#[derive(Debug, PartialEq, Eq)]
pub struct TooManyWrong;

pub fn correct(word: &mut [u8]) -> Result<usize, TooManyWrong> {
    let n = word.len();
    if !(PARITY..=MAX_WORD).contains(&n) || word.iter().any(|&c| c >= 32) {
        return Err(TooManyWrong);
    }
    let s = syndromes(word);
    if s.iter().all(|&x| x == 0) {
        return Ok(0);
    }
    let (mut lambda, mut previous) = (vec![1u8], vec![1u8]);
    let (mut length, mut shift, mut last) = (0usize, 1usize, 1u8);
    for r in 0..PARITY {
        let delta = (1..=length).fold(s[r], |d, i| d ^ mul(*lambda.get(i).unwrap_or(&0), s[r - i]));
        if delta == 0 {
            shift += 1;
            continue;
        }
        let factor = div(delta, last);
        let mut next = lambda.clone();
        next.resize(next.len().max(previous.len() + shift), 0);
        for (i, &b) in previous.iter().enumerate() {
            next[i + shift] ^= mul(factor, b);
        }
        if 2 * length <= r {
            previous = std::mem::replace(&mut lambda, next);
            length = r + 1 - length;
            last = delta;
            shift = 1;
        } else {
            lambda = next;
            shift += 1;
        }
    }
    if length > CORRECTS {
        return Err(TooManyWrong);
    }
    let omega: Vec<u8> = (0..PARITY)
        .map(|k| (0..=k).fold(0, |o, i| o ^ mul(*lambda.get(i).unwrap_or(&0), s[k - i])))
        .collect();
    let derivative: Vec<u8> = (0..lambda.len()).map(|i| if i % 2 == 0 { *lambda.get(i + 1).unwrap_or(&0) } else { 0 }).collect();
    let mut found = 0;
    for power in 0..n {
        let inverse = alpha(31 - power);
        if evaluate(&lambda, inverse) != 0 {
            continue;
        }
        let slope = evaluate(&derivative, inverse);
        if slope == 0 {
            return Err(TooManyWrong);
        }
        word[n - 1 - power] ^= div(evaluate(&omega, inverse), slope);
        found += 1;
    }
    if found != length {
        return Err(TooManyWrong);
    }
    if syndromes(word).iter().any(|&x| x != 0) {
        return Err(TooManyWrong);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn word(data: &[u8]) -> Vec<u8> {
        let mut w = data.to_vec();
        w.extend_from_slice(&parity(data));
        w
    }

    #[test]
    fn the_field_is_whole_and_the_generator_vanishes_at_its_roots() {
        let mut seen = FIELD.exp[..31].to_vec();
        seen.sort_unstable();
        assert_eq!(seen, (1..32).collect::<Vec<u8>>());
        let g = generator();
        for j in 1..=PARITY {
            assert_eq!(g.iter().fold(0, |s, &c| mul(s, alpha(j)) ^ c), 0);
        }
        assert_eq!(syndromes(&word(&[3; 18])), [0; PARITY]);
    }

    proptest! {
        #[test]
        fn up_to_two_wrong_letters_are_put_back(
            data in proptest::collection::vec(0u8..32, 1..=25),
            wrong in proptest::collection::vec((0usize..31, 1u8..32), 0..=CORRECTS),
        ) {
            let good = word(&data);
            let mut read = good.clone();
            let mut places = std::collections::BTreeSet::new();
            for (place, flip) in wrong {
                if places.insert(place % good.len()) {
                    read[place % good.len()] ^= flip;
                }
            }
            prop_assert_eq!(correct(&mut read), Ok(places.len()));
            prop_assert_eq!(read, good);
        }

        #[test]
        fn three_or_four_wrong_letters_are_refused_never_miscorrected(
            data in proptest::collection::vec(0u8..32, 1..=25),
            places in proptest::sample::subsequence((0usize..31).collect::<Vec<_>>(), 3..=4),
            flips in proptest::collection::vec(1u8..32, 4),
        ) {
            let good = word(&data);
            let places: Vec<usize> = places.into_iter().filter(|&p| p < good.len()).collect();
            prop_assume!(places.len() >= 3);
            let mut read = good;
            for (p, f) in places.iter().zip(&flips) {
                read[*p] ^= f;
            }
            prop_assert_eq!(correct(&mut read), Err(TooManyWrong));
        }
    }

    #[test]
    fn letters_outside_the_field_and_odd_lengths_are_refused() {
        let mut w = word(&[1; 10]);
        w[0] = 32;
        assert_eq!(correct(&mut w), Err(TooManyWrong));
        assert_eq!(correct(&mut [0; 5]), Err(TooManyWrong));
        assert_eq!(correct(&mut [0; 32]), Err(TooManyWrong));
    }
}
