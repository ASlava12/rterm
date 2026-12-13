local denied, errors = 0, 0
return function(line, line_number)
    if contains(line, "DENIED") then
        denied = denied + 1
    end
    if contains(line, "ERROR") then
        errors = errors + 1
    end
end, function()
    return tostring("denied=" .. denied .. " errors=" .. errors)
end
