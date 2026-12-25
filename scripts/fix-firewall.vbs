Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("Shell.Application")
dir = fso.GetParentFolderName(WScript.ScriptFullName)
ps1 = fso.BuildPath(dir, "fix-firewall.ps1")
If Not fso.FileExists(ps1) Then
    MsgBox "Not found: " & ps1, 16, "Web_Keyboard"
    WScript.Quit 1
End If
shell.ShellExecute "powershell.exe", "-NoProfile -ExecutionPolicy Bypass -NoExit -File """ & ps1 & """", "", "runas", 1
