export class G2AOriginError extends Error {
    code;
    httpStatus;
    constructor(code, httpStatus, message) {
        super(message);
        this.code = code;
        this.httpStatus = httpStatus;
    }
}
export function validateExecuteRequest(value, slotId, epoch) {
    if (!value || typeof value !== "object" || Array.isArray(value)) {
        throw new G2AOriginError("invalid_request", 400, "Execute payload must be an object");
    }
    if (!["invoke", "cancel", "deliver_chat"].includes(value.kind) ||
        typeof value.execution_id !== "string" || !value.execution_id ||
        !Number.isSafeInteger(value.epoch) || value.epoch < 1) {
        throw new G2AOriginError("invalid_request", 400, "Invalid execute kind, epoch or execution_id");
    }
    if (value.slot_id !== slotId)
        throw new G2AOriginError("permission_denied", 403, "Slot mismatch");
    if (value.epoch !== epoch)
        throw new G2AOriginError("stale_context", 409, "Epoch mismatch");
    if (!value.args || typeof value.args !== "object" || Array.isArray(value.args)) {
        throw new G2AOriginError("invalid_arguments", 400, "args must be an object");
    }
}
