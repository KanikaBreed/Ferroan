
        -- 512 non-integer keys fill held's node part exactly, so one more key
        -- resizes it from 512 to 1024 nodes
        held = {}
        for i = 0, 511 do
            held[i + 0.5] = true
        end
        -- Only reachable through held's node part
        held[0.5] = table.create(1500, 0)
        held[1.5] = table.create(1500, 0)
        cache = setmetatable({}, { __mode = "v" })
        cache.x = held[0.5]

        -- Set up front so nothing below allocates besides the buffers and the resize
        grew = 0
        kept = 0
        fill = table.create(1024)
        local sizes = {4096, 256, 16}
        local n = 0
        local function fill_up()
            for _, size in sizes do
                while n < 1024 do
                    local ok, b = pcall(buffer.create, size)
                    if not ok then
                        break
                    end
                    n += 1
                    fill[n] = b
                end
            end
        end
        local function grow()
            held[512.5] = true
        end

        fill_up()
        grew = if pcall(grow) then 1 else 0
        fill_up()
        kept = if cache.x ~= nil then 1 else 0
    