use super::DATA;

pub(super) fn sift4(left: &[char], right: &[char]) -> usize {
    let (mut a, mut b) = (0, 0);
    let (mut longest, mut local, mut transpositions) = (0, 0, 0);
    let mut offsets: Vec<(usize, usize, bool)> = Vec::new();
    while a < left.len() && b < right.len() {
        if left[a] == right[b] {
            local += 1;
            let mut transposed = false;
            let mut index = 0;
            while index < offsets.len() {
                let (old_a, old_b, old_transposed) = offsets[index];
                if a <= old_a || b <= old_b {
                    transposed = b.abs_diff(a) >= old_b.abs_diff(old_a);
                    if transposed || !old_transposed {
                        transpositions += 1;
                    }
                    if !transposed {
                        offsets[index].2 = true;
                    }
                    break;
                }
                if a > old_b && b > old_a {
                    offsets.remove(index);
                } else {
                    index += 1;
                }
            }
            offsets.push((a, b, transposed));
            a += 1;
            b += 1;
        } else {
            longest += std::mem::take(&mut local);
            let at = a.min(b);
            (a, b) = (at + 1, at + 1);
            for shift in 0..5 {
                if left.get(at + shift) == right.get(at) {
                    (a, b) = (at + shift, at);
                    break;
                }
                if right.get(at + shift) == left.get(at) {
                    (a, b) = (at, at + shift);
                    break;
                }
            }
        }
        if a >= left.len() || b >= right.len() {
            longest += std::mem::take(&mut local);
            let at = a.min(b);
            (a, b) = (at, at);
        }
    }
    (left.len().max(right.len()) + transpositions).saturating_sub(longest + local)
}

pub(super) fn jaro_winkler(left: &[char], right: &[char]) -> f64 {
    let max = left.len().max(right.len());
    if max < 2 || left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let range = max / 2 - 1;
    let mut marked_left = vec![false; max];
    let mut marked_right = vec![0u8; max];
    let mut common = 0;
    // The reference checks right-side flags at the search index and marks the
    // current index. Preserve this ordering because it affects suggestion ranks.
    for i in 0..left.len() {
        for j in i.saturating_sub(range)..(i + range + 1).min(right.len()) {
            if marked_right[j] != 1 && left.get(j) == right.get(i) {
                marked_left[j] = true;
                marked_right[i] = 1;
                common += 1;
                break;
            }
        }
    }
    if common == 0 {
        return 0.0;
    }
    let mut matched_right = right
        .iter()
        .zip(&marked_right)
        .filter(|&(_, &flag)| flag == 1);
    let mut transpositions = 0;
    for (&letter, _) in left.iter().zip(&marked_left).filter(|&(_, marked)| *marked) {
        let matched = matched_right
            .next()
            .map(|(&ch, _)| ch)
            .or(right.last().copied());
        transpositions += usize::from(Some(letter) != matched);
    }
    transpositions /= 2;

    let min = left.len().min(right.len());
    let mut similar = 0;
    if min > common {
        for (&letter, _) in left
            .iter()
            .zip(&marked_left)
            .filter(|&(_, marked)| !*marked)
        {
            if let Some(neighbors) = DATA.distance.get(&letter) {
                for (&candidate, flag) in right.iter().zip(&mut marked_right) {
                    if *flag == 0
                        && let Some(&score) = neighbors.get(&candidate)
                    {
                        similar += score;
                        *flag = 2;
                        break;
                    }
                }
            }
        }
    }
    let similarity = similar as f64 / 10.0 + common as f64;
    let mut weight = (similarity / left.len() as f64
        + similarity / right.len() as f64
        + (common as f64 - transpositions as f64) / common as f64)
        / 3.0;
    if weight > 0.666 {
        let prefix = left
            .iter()
            .zip(right)
            .take(4)
            .take_while(|(a, b)| a == b)
            .count();
        weight += prefix as f64 * 0.1 * (1.0 - weight);
        if min > 4 && common > prefix + 1 && 2 * common >= min + prefix {
            weight += (1.0 - weight) * (common - prefix - 1) as f64
                / (left.len() * right.len() - prefix * 2 + 2) as f64;
        }
    }
    weight
}
