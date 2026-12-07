# Test-only Go build overlay. Do not store the body, text, session or token.
function Add-ChatAckOverlay($replace){
    $source=(Resolve-Path "$root/intelligent-hub/internal/server/http_server.go").Path
    $code=[IO.File]::ReadAllText($source)
    $before='if errOp := engine.HandleChatSend(coreID, sid, m); errOp != nil {'
    $after='writeReplyAccepted(w, env.RequestID, &sid, map[string]any{"delivered": true})'
    $queue='case "queue.submit":'
    foreach ($needle in $before,$after,$queue,'"net/http"'){
        if ([regex]::Matches($code,[regex]::Escape($needle)).Count -ne 1){throw 'unexpected Hub chat fixture anchor'}
    }
    $trace=@'
            idBytes, err := hex.DecodeString(m.MessageID)
            if err != nil || len(idBytes) != 16 { panic("unexpected fixture message ID") }
            f, err := os.OpenFile("send-ids.txt", os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
            if err != nil { panic(err) }
            if _, err := fmt.Fprintln(f, m.MessageID); err != nil { panic(err) }
            if err := f.Close(); err != nil { panic(err) }
'@
    $drop=@'
            if err := os.Rename("arm-chat-drop", "used-chat-drop"); err == nil {
                // Same authorized arguments, same ID; this extra dispatch is from
                // the fixture, not a second Core request or a second Agent send.
                if errOp := engine.HandleChatSend(coreID, sid, m); errOp != nil { panic("duplicate rejected") }
                if err := os.WriteFile("unacked-id.txt", []byte(m.MessageID), 0600); err != nil { panic(err) }
                panic(http.ErrAbortHandler) // no bytes of the accepted reply reach Core
            } else if !os.IsNotExist(err) { panic(err) }
'@
    $dst="$work/http_server.go"
    if ($ChatPreDelivery){$drop='';Add-PreDeliveryOverlay $replace}
    $code=$code.Replace('"net/http"',"`"net/http`"`n`"os`"").Replace($before,"$trace`n$before").Replace($after,"$drop`n$after").Replace($queue,$queue+' if err := os.WriteFile("queue-seen", []byte("1"), 0600); err != nil { panic(err) }')
    [IO.File]::WriteAllText($dst,$code,$utf8)
    $replace[$source]=$dst
}
