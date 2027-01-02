$ErrorActionPreference = 'Stop'
$root = $env:KEA_STATE_DIR
$user = [Security.Principal.WindowsIdentity]::GetCurrent().User
if (![IO.Directory]::Exists($root)) {
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner($user)
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $user, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'
    ))
    [void][IO.Directory]::CreateDirectory($root, $acl)
}
$acl = [IO.Directory]::GetAccessControl($root)
$trusted = @($user.Value, 'S-1-5-18', 'S-1-5-32-544')
if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trusted) { exit 1 }
foreach ($ace in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
    if ($ace.AccessControlType -eq 'Allow' -and $ace.IdentityReference.Value -notin $trusted) {
        exit 1
    }
}
