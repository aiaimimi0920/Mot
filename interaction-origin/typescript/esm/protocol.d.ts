export declare class G2AOriginError extends Error {
    readonly code: string;
    readonly httpStatus: number;
    constructor(code: string, httpStatus: number, message: string);
}
export declare function validateExecuteRequest(value: any, slotId: string, epoch: number): void;
