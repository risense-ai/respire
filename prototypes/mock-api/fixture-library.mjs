// Synthetic admission only: no filesystem, backup, credential access or conversion.
export function libraryFixture({local = "ready", migrationCredentials = false} = {}, scenario, scope, problem) {
  if (!["ready","uninitialized","locked","unavailable"].includes(local))
    throw new Error("Unknown explicit library fixture state.");
  let transitions = 0;
  const destination = () => ({instance_id:"preview",generation:scope().generation + transitions,data_dir:`fixture://${scenario}/library`});
  return {
    health(data, headers) {
      const authenticated = headers.authorization === "Bearer synthetic-preview-only";
      return {...data,status:local === "ready" ? "ready" : "degraded",
        capabilities:[...data.capabilities,"readiness.v1","library.create.v1","library.migrate.v1"],
        ...(authenticated ? {...destination(),store_ready:local === "ready",
          readiness:{local,migration:local === "ready" ? "none" : local === "locked" ? "required" : "unknown",sync:"unbound"}} : {})};
    },
    route({key,body,url,headers,ok}) {
      if (!["POST /v1/library/create","POST /v1/library/migrate"].includes(key)) return;
      if (headers.origin || headers.cookie || [...url.searchParams.keys()].some(key=>key !== "scenario"))
        problem(400,"invalid_request","Only the synthetic scenario selector is allowed.");
      if (!body || typeof body !== "object" || Array.isArray(body) ||
          Object.keys(body).some(key=>!["instance_id","generation","data_dir"].includes(key)) ||
          typeof body.instance_id !== "string" || typeof body.data_dir !== "string" ||
          !Number.isSafeInteger(body.generation) || body.generation < 0)
        problem(400,"invalid_request","Supply the exact health destination object.");
      const expected = destination();
      const create = key.endsWith("/create");
      if (local !== (create ? "uninitialized" : "locked") ||
          Object.keys(expected).some(key=>body[key] !== expected[key]))
        problem(409,"library_conflict","Library destination changed");
      if (!create && !migrationCredentials)
        problem(409,"migration_incomplete","Synthetic legacy credentials are unavailable.");
      local = "ready";
      transitions++;
      return ok({local:"ready"},create ? 201 : 200);
    }
  };
}
