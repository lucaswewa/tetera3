/**
 * A fixture of the service's document, for the typed facades' tests (ADR-0022): written as
 * openapi-typescript writes `schema.d.ts`, for three Things, two of whose names begin alike,
 * `camera` and `camera_stage_mapping`, so that their schemas' names could be read wrongly.
 */

/** An operation, as far as the facades read it. */
interface Operation {
  responses: { 200: { content: { 'application/json': unknown } } }
}

/** The methods a path may have. */
type Method = 'get' | 'put' | 'post' | 'delete' | 'options' | 'head' | 'patch' | 'trace'

/**
 * A path with the methods given, and each other one `?: never`, as openapi-typescript writes
 * it. Not `{ get?: never } & { get: Operation }`: that intersection is `never`, and `never`
 * extends everything, so every property would read as writable.
 */
type Path<Methods extends Partial<Record<Method, Operation>>> = {
  parameters: { query?: never; header?: never; path?: never; cookie?: never }
} & { [M in Exclude<Method, keyof Methods>]?: never } & Methods

/** The fixture's paths. */
export interface paths {
  '/api/v1/things/': Path<{ get: Operation }>
  '/api/v1/thing_descriptions/': Path<{ get: Operation }>
  '/api/v1/action_invocations/{id}': Path<{ get: Operation; delete: Operation }>
  '/api/v1/stage/': Path<{ get: Operation }>
  '/api/v1/stage/position': Path<{ get: Operation }>
  '/api/v1/stage/speed': Path<{ get: Operation; put: Operation }>
  '/api/v1/stage/speed/reset': Path<{ post: Operation }>
  '/api/v1/stage/move': Path<{ get: Operation; post: Operation }>
  '/api/v1/stage/home': Path<{ get: Operation; post: Operation }>
  '/api/v1/stage/arrived': Path<{ get: Operation }>
  '/api/v1/stage/properties': Path<{ get: Operation; put: Operation }>
  '/api/v1/camera/': Path<{ get: Operation }>
  '/api/v1/camera/exposure': Path<{ get: Operation; put: Operation }>
  '/api/v1/camera/capture': Path<{ get: Operation; post: Operation }>
  '/api/v1/camera_stage_mapping/': Path<{ get: Operation }>
  '/api/v1/camera_stage_mapping/matrix': Path<{ get: Operation; put: Operation }>
  '/api/v1/camera_stage_mapping/calibrate': Path<{ get: Operation; post: Operation }>
}

/** The fixture's schemas. */
export interface components {
  schemas: {
    stage_position_value: { x: number; y: number }
    stage_speed_value: number
    stage_move_input: { x: number; y: number; relative?: boolean }
    stage_move_output: { x: number; y: number }
    stage_move_invocation: { status: string }
    stage_home_input: null
    stage_home_output: null
    stage_arrived_data: { x: number; y: number }
    camera_exposure_value: number
    camera_capture_input: { gain?: number }
    camera_capture_output: string
    camera_stage_mapping_matrix_value: number[][]
    camera_stage_mapping_calibrate_input: { steps: number }
    camera_stage_mapping_calibrate_output: number[][]
    InvocationStatus: 'pending' | 'running' | 'completed' | 'cancelled' | 'error'
  }
}

/** The fixture's document, for the facades' type parameter. */
export interface Fixture {
  readonly schemas: components['schemas']
  readonly paths: paths
}
