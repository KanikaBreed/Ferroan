
        function LLEvents.moving_start()
            local hoard = {}
            for i = 1, 500 do
                hoard[i] = string.rep("x", 64) .. tostring(i)
            end
            kept = hoard
            reading = gcinfo()
        end
        function LLEvents.moving_end()
            reading = gcinfo()
        end
    