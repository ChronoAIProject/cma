verus! {

pub open spec fn export_selector_rule(
    metric: &str, cluster: &str, namespace: &str, path: &str, identity: &str,
    is_volume: bool, quoted_names: &str, rendered: Seq<char>,
) -> bool {
    let scope = "{cluster=\""@ + cluster@ + "\",namespace=\""@ + namespace@;
    let target = "\",job=\""@ + "kubelet"@ + "\",metrics_path=\""@ + path@ + "\","@ + identity@;
    let container = if is_volume { seq![] } else { ",container=\"runtime\""@ };
    rendered =~= metric@ + scope + target + "=~"@ + quoted_names@ + container + seq!['}']
}

pub open spec fn escaped_selector_prefix(name: Seq<char>, count: nat) -> Seq<char>
    decreases count
{
    if count == 0 {
        seq![]
    } else {
        let prefix = escaped_selector_prefix(name, (count - 1) as nat);
        let ch = name[count as int - 1];
        if ch == '.' {
            prefix.push('\\').push('.')
        } else {
            prefix.push(ch)
        }
    }
}

pub open spec fn selector_name_progress(
    before: Seq<char>, name: Seq<char>, rest: Seq<char>, after: Seq<char>,
) -> bool {
    let consumed = name.len() - rest.len();
    &&& 0 <= consumed
    &&& rest =~= name.skip(consumed)
    &&& after =~= before + escaped_selector_prefix(name, consumed as nat)
}

pub open spec fn selector_name_rule(before: Seq<char>, name: Seq<char>, after: Seq<char>) -> bool {
    after =~= before + escaped_selector_prefix(name, name.len())
}

pub open spec fn selector_pattern_prefix(names: Seq<String>, count: nat) -> Seq<char>
    decreases count
{
    if count == 0 {
        "^(?:"@
    } else {
        let prefix = selector_pattern_prefix(names, (count - 1) as nat);
        let name = names[count as int - 1]@;
        let escaped = escaped_selector_prefix(name, name.len());
        if count == 1 {
            prefix + escaped
        } else {
            prefix.push('|') + escaped
        }
    }
}

pub open spec fn selector_pattern_rule(names: Seq<String>, pattern: Seq<char>) -> bool {
    pattern =~= selector_pattern_prefix(names, names.len()) + ")$"@
}

}
