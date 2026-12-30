verus! {

pub open spec fn nyxid_requirements_catalog_result(missing: bool,alias: bool,result: bool) -> bool {
    result == (missing && alias)
}

pub open spec fn nyxid_requirements_route_result(missing: bool,route: Option<&str>,result: Option<&str>) -> bool {
    &&& (result is Some) == (missing && route is Some)
    &&& result is Some ==> result->0@ == route->0@
}

pub open spec fn nyxid_requirements_probe_result(requested: &str,satisfied: bool,
    binding: Option<NyxidRequirementBinding>,result: Option<NyxidRequirementProbe>) -> bool {
    &&& (result is Some) == (satisfied && binding is Some)
    &&& result is Some ==> {
        let row = binding->0;
        let observed = result->0;
        &&& observed.id@ == row.id@
        &&& observed.slug@ == row.slug@
        &&& observed.github == (requested@ == "api-github"@ || row.slug@ == "api-github"@
            || row.catalog_slug is Some && row.catalog_slug->0@ == "api-github"@)
    }
}
}
