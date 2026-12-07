export declare function validateArgsAgainstSchema(args: Record<string, unknown>, schema?: Record<string, unknown>, prefix?: string, depth?: number): string | null;
export declare class SchemaBuilder {
    private additional;
    private properties;
    private required;
    constructor(additional?: boolean);
    static object(allowAdditional?: boolean): SchemaBuilder;
    private addProp;
    string(name: string, required?: boolean, options?: {
        minLength?: number;
        maxLength?: number;
    }): this;
    stringEnum(name: string, values: string[], required?: boolean): this;
    integer(name: string, required?: boolean, options?: {
        minimum?: number;
        maximum?: number;
    }): this;
    number(name: string, required?: boolean, options?: {
        minimum?: number;
        maximum?: number;
    }): this;
    boolean(name: string, required?: boolean): this;
    stringArray(name: string, required?: boolean, options?: {
        minItems?: number;
        maxItems?: number;
    }): this;
    objectField(name: string, childSchema: Record<string, unknown>, required?: boolean): this;
    allowAdditional(allow?: boolean): this;
    build(): Record<string, unknown>;
}
