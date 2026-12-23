--!strict
-- Bow/crossbow `Comb` aiming, ballistic velocity solve, scatter, and swept projectile launch.

export type LaunchOptions = {
    speed: number?,
    gravity: number?,
    kind: string?,
    sfx: string?,
    spread_yaw_rad: number?,
    spread_pitch_rad: number?,
}

local Ranged = {}

local DEFAULT_ARROW_SPEED = 38.0
local DEFAULT_BOLT_SPEED = 55.0
local DEFAULT_GRAVITY = 9.81

--- Solves the low-arc ballistic velocity to hit `target` from `origin` at `speed`.
--- Returns nil when the target is out of range for the given speed/gravity.
function Ranged.ballistic_velocity(origin: vector, target: vector, speed: number, gravity: number): vector?
    if speed <= 0.0 then
        return nil
    end
    local dx = target.x - origin.x
    local dy = target.y - origin.y
    local dz = target.z - origin.z
    local dist = math.sqrt(dx * dx + dz * dz)
    if gravity <= 0.00001 then
        local len = math.sqrt(dx * dx + dy * dy + dz * dz)
        if len <= 0.000001 then
            return nil
        end
        return vector.create(dx / len * speed, dy / len * speed, dz / len * speed)
    end
    if dist <= 0.0001 then
        return vector.create(0, speed, 0)
    end
    local g = math.abs(gravity)
    local v2 = speed * speed
    local disc = v2 * v2 - g * (g * dist * dist + 2.0 * dy * v2)
    if disc < 0.0 then
        return nil
    end
    local tan_theta = (v2 - math.sqrt(disc)) / (g * dist)
    local cos_theta = 1.0 / math.sqrt(1.0 + tan_theta * tan_theta)
    local horiz_speed = speed * cos_theta
    local vert_speed = horiz_speed * tan_theta
    return vector.create(dx / dist * horiz_speed, vert_speed, dz / dist * horiz_speed)
end

--- Applies deterministic yaw/pitch scatter to a launch velocity.
function Ranged.apply_scatter(velocity: vector, yaw_rad: number, pitch_rad: number): vector
    local speed = math.sqrt(velocity.x * velocity.x + velocity.y * velocity.y + velocity.z * velocity.z)
    if speed <= 0.000001 then
        return velocity
    end
    local fx = velocity.x / speed
    local fy = velocity.y / speed
    local fz = velocity.z / speed
    -- Local orthonormal basis (right, up) around aim forward = velocity / speed.
    local rx = -fz
    local rz = fx
    local rlen = math.sqrt(rx * rx + rz * rz)
    if rlen <= 0.000001 then
        rx, rz, rlen = 1.0, 0.0, 1.0
    end
    rx /= rlen
    rz /= rlen
    local ry = 0.0
    local ux = ry * fz - rz * fy
    local uy = rz * fx - rx * fz
    local uz = rx * fy - ry * fx
    local cy = math.cos(yaw_rad)
    local sy = math.sin(yaw_rad)
    local yx = fx * cy + rx * sy
    local yy = fy * cy + ry * sy
    local yz = fz * cy + rz * sy
    local cp = math.cos(pitch_rad)
    local sp = math.sin(pitch_rad)
    local px = yx * cp + ux * sp
    local py = yy * cp + uy * sp
    local pz = yz * cp + uz * sp
    return vector.create(px * speed, py * speed, pz * speed)
end

--- Returns an aim direction from origin to target (or forward -Z when coincident).
function Ranged.aim_direction(origin: vector, target: vector): vector
    local dx = target.x - origin.x
    local dy = target.y - origin.y
    local dz = target.z - origin.z
    local len = math.sqrt(dx * dx + dy * dy + dz * dz)
    if len <= 0.000001 then
        return vector.create(0, 0, -1)
    end
    return vector.create(dx / len, dy / len, dz / len)
end

--- Computes initial projectile velocity for `kind` (`"arrow"`, `"bolt"`).
function Ranged.compute_launch(origin: vector, target: vector, kind: string?, opts: LaunchOptions?): vector?
    local is_bolt = kind ~= nil and string.lower(kind) == "bolt"
    local speed = if opts ~= nil and opts.speed ~= nil
        then opts.speed
        else if is_bolt then DEFAULT_BOLT_SPEED else DEFAULT_ARROW_SPEED
    local gravity = if opts ~= nil and opts.gravity ~= nil then opts.gravity else DEFAULT_GRAVITY
    local velocity = Ranged.ballistic_velocity(origin, target, speed, gravity)
    if velocity == nil then
        return nil
    end
    local yaw = if opts ~= nil and opts.spread_yaw_rad ~= nil then opts.spread_yaw_rad else 0.0
    local pitch = if opts ~= nil and opts.spread_pitch_rad ~= nil then opts.spread_pitch_rad else 0.0
    if yaw ~= 0.0 or pitch ~= 0.0 then
        velocity = Ranged.apply_scatter(velocity, yaw, pitch)
    end
    return velocity
end

--- Aims and fires an arrow/bolt through `engine.cmd.launch_projectile`.
function Ranged.launch(owner: number, origin: vector, target: vector, kind: string?, opts: LaunchOptions?): boolean
    local projectile_kind = kind or "arrow"
    local velocity = Ranged.compute_launch(origin, target, projectile_kind, opts)
    if velocity == nil then
        return false
    end
    engine.cmd.launch_projectile(owner, origin, velocity, projectile_kind)
    local sfx = if opts ~= nil and opts.sfx ~= nil then opts.sfx else if projectile_kind == "bolt" then "BOW_FIRE_BOLT" else "BOW_FIRE_ARROW"
    engine.cmd.play_sfx(sfx, origin, 25.0)
    return true
end

--- Selects `"bolt"` for crossbows and `"arrow"` for regular bows.
function Ranged.projectile_kind_for_weapon(weapon_name: string): string
    local upper = string.upper(weapon_name)
    if string.find(upper, "CBOW") ~= nil or string.find(upper, "CROSSBOW") ~= nil then
        return "bolt"
    end
    return "arrow"
end

return Ranged
