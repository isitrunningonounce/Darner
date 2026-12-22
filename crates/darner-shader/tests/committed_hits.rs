//! The replacement shaders read a ray query's committed triangle only behind a committed hit:
//! DXR leaves the triangle and instance getters undefined on a miss, and RDNA 4 reads out of
//! bounds there (the translator's own queries: `emit/rayquery.rs`, `ray_committed`). Likewise
//! the candidate's getters only after `Proceed()` gave a candidate.

use std::collections::HashMap;

const ON_A_HIT: [&str; 11] = [
    ".CommittedTriangleFrontFace(",
    ".CommittedTriangleBarycentrics(",
    ".CommittedInstanceContributionToHitGroupIndex(",
    ".CommittedInstanceIndex(",
    ".CommittedInstanceID(",
    ".CommittedGeometryIndex(",
    ".CommittedPrimitiveIndex(",
    ".CommittedObjectToWorld",
    ".CommittedWorldToObject",
    ".CommittedObjectRayOrigin(",
    ".CommittedObjectRayDirection(",
];

/// Whether `code` (a block's header) lets only lanes with a committed triangle in: its `if`
/// tests the status, or one of the bools `hits` made of it.
fn tests_a_hit(code: &str, hits: &HashMap<String, bool>) -> bool {
    let Some(at) = code.rfind("if") else { return false };
    let test = code[at + 2..].trim();
    if test.contains("!=") || test.contains("||") {
        return false;
    }
    let name = test.trim_start_matches('(').trim_end_matches(')').trim();
    test.contains("COMMITTED_TRIANGLE_HIT") || hits.get(name).is_some_and(|&only| only)
}

/// The getters `text` reads, and the lines (from 1) of those no hit test (committed) or no
/// `Proceed()` (candidate) stands before.
fn unguarded(text: &str) -> (usize, Vec<usize>) {
    let code: String = text.lines().map(|l| l.split("//").next().unwrap_or_default().to_owned() + "\n").collect();
    // The bools that hold the hit test and nothing else but `false`.
    let mut hits: HashMap<String, bool> = HashMap::new();
    for statement in code.split([';', '{', '}']) {
        let Some((to, value)) = statement.split_once(" = ") else { continue };
        let Some(name) = to.split_whitespace().last() else { continue };
        let is = value.contains(".CommittedStatus()") && value.contains("== COMMITTED_TRIANGLE_HIT") && !value.contains('?');
        *hits.entry(name.to_owned()).or_insert(true) &= is || value.trim() == "false";
    }
    let (mut read, mut wrong) = (0, Vec::new());
    let (mut headers, mut from): (Vec<&str>, usize) = (Vec::new(), 0);
    for (i, c) in code.char_indices() {
        match c {
            '{' => headers.push(&code[from..i]),
            '}' => {
                headers.pop();
            }
            '.' => {
                let committed = ON_A_HIT.iter().any(|g| code[i..].starts_with(g));
                let candidate = code[i..].starts_with(".Candidate") && !code[i..].starts_with(".CandidateType(");
                if !committed && !candidate {
                    continue;
                }
                read += 1;
                let good = if committed {
                    let own = &code[from..i];
                    tests_a_hit(own, &hits)
                        || own.contains("== COMMITTED_TRIANGLE_HIT) ?")
                        || headers.iter().any(|h| tests_a_hit(h, &hits))
                } else {
                    let query = code[..i].rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default();
                    let step = format!("{query}.Proceed()");
                    // The body of `while (q.Proceed())`, or what follows `if (!more) { break; }`.
                    headers.iter().any(|h| h.contains("while") && h.contains(&step))
                        || code[..i].rfind(&step).is_some_and(|at| code[at..i].contains("break;"))
                };
                if !good {
                    wrong.push(code[..i].matches('\n').count() + 1);
                }
                continue;
            }
            ';' => {}
            _ => continue,
        }
        from = i + 1;
    }
    (read, wrong)
}

#[test]
fn replacement_shaders_read_a_triangle_only_where_there_is_one() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../shaders/replace");
    let mut read = 0;
    for entry in std::fs::read_dir(dir).expect("the replacement shaders") {
        let path = entry.expect("an entry").path();
        if !path.extension().is_some_and(|e| e == "hlsl" || e == "hlsli") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a shader's text");
        let (n, wrong) = unguarded(&text);
        assert!(wrong.is_empty(), "{}: lines {wrong:?}", path.display());
        read += n;
    }
    assert!(read > 1000, "{read}");
}

#[test]
fn a_getter_without_its_test_is_found() {
    let lines = |text: &str| unguarded(text).1;
    let status = "q.CommittedStatus() == COMMITTED_TRIANGLE_HIT";
    // Behind the test itself, a bool of it, or a choice on it.
    assert!(lines(&format!("if ({status})\n{{\nx = q.CommittedPrimitiveIndex();\n}}")).is_empty());
    assert!(lines(&format!("bool h = false;\nh = {status};\nif (h)\n{{\nif (a)\n{{\nx = q.CommittedInstanceID();\n}}\n}}")).is_empty());
    assert!(lines(&format!("x = ({status}) ? q.CommittedInstanceID() : 0u;")).is_empty());
    // Not behind it, in its else, after its block, or on a bool that something else sets too.
    assert_eq!(lines(&format!("bool h = {status};\nx = q.CommittedObjectToWorld3x4();")), [2]);
    assert_eq!(lines(&format!("if ({status})\n{{\n}}\nelse\n{{\nx = q.CommittedInstanceID();\n}}")), [6]);
    assert_eq!(lines(&format!("if ({status})\n{{\n}}\nx = q.CommittedGeometryIndex();")), [4]);
    assert_eq!(lines(&format!("bool h = {status};\nh = true;\nif (h)\n{{\nx = q.CommittedInstanceID();\n}}")), [5]);
    // A candidate's: in the loop over `Proceed()`, not before or after it.
    assert!(lines("while (q.Proceed())\n{\nx = q.CandidateInstanceID();\n}").is_empty());
    assert!(lines("for (;;)\n{\nm = q.Proceed();\nif (!m)\n{\nbreak;\n}\nx = q.CandidatePrimitiveIndex();\n}").is_empty());
    assert_eq!(lines("while (q.Proceed())\n{\n}\nx = q.CandidateInstanceID();"), [4]);
    assert_eq!(lines("m = q.Proceed();\nx = q.CandidateInstanceID();"), [2]);
}
