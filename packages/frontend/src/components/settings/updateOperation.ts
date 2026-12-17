let sequence = 0;

/** Record only the operation and its outcome. Shell failures may contain private host details. */
export async function updateOperation<T>(
  operation: "check" | "download" | "cancel" | "install" | "beta" | "notes" | "impact" | "ssh_status" | "ssh_update" | "remember_version" | "rename",
  action: () => Promise<T>,
): Promise<T> {
  const start = performance.now();
  const context = `operation=settings_update_${operation} operation_id=${globalThis.crypto?.randomUUID?.() ?? ++sequence} attempt=1`;
  console.info(`settings_update_started ${context}`);
  try {
    const result = await action();
    const outcome = result === "otherClients" || result === "activeWork" ? result : "ok";
    console.info(`settings_update_completed ${context} outcome=${outcome} duration_ms=${Math.round(performance.now() - start)}`);
    return result;
  } catch (cause) {
    console.warn(`settings_update_completed ${context} outcome=failed error_kind=shell_request duration_ms=${Math.round(performance.now() - start)}`);
    throw cause;
  }
}
