set -euo pipefail
fail() {
    echo 'Kea requires a non-root WSL2 distribution with bubblewrap, user namespaces and Windows interop disabled. No command ran. Choose Approve for me or Full access to run Git Bash locally.' >&2
    exit 125
}
[[ $EUID -ne 0 && -x /usr/bin/bwrap && -x /usr/bin/wslpath ]] || fail
grep -qi 'microsoft-standard-WSL2' /proc/sys/kernel/osrelease || fail
# binfmt is a kernel service. A private mount or an empty PATH alone does
# not prevent a matching executable from reaching the Windows host.
for rule in /proc/sys/fs/binfmt_misc/WSLInterop*; do
    if [[ -e "$rule" ]] && grep -q '^enabled' "$rule"; then fail; fi
done
[[ -r /proc/sys/fs/binfmt_misc/status ]] || fail
bootstrap=$1
deadline=$2
shift 2
args=(--unshare-all --unshare-user --disable-userns --cap-drop ALL --die-with-parent
      --new-session --clearenv --proc /proc --dev /dev --size 67108864 --tmpfs /tmp
      --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/lib /lib
      --symlink usr/lib64 /lib64 --setenv PATH /tools:/usr/bin:/bin
      --setenv LANG C.UTF-8 --setenv HOME /work --setenv TMPDIR /scratch
      --chdir /work)
for dest in work scratch tools context harness ui project-tools global-tools; do
    if [[ "$1" != - ]]; then
        source_dir=$(/usr/bin/wslpath -u "$1") || fail
        [[ "$source_dir" == /* && -d "$source_dir" ]] || fail
        if [[ "$dest" == tools ]]; then args+=(--ro-bind "$source_dir" "/$dest")
        else args+=(--bind "$source_dir" "/$dest"); fi
        case "$dest" in
            context) args+=(--setenv KEA_CONTEXT /context/transcript.json);;
            harness) args+=(--setenv KEA_HARNESS /harness);;
            ui) args+=(--setenv KEA_UI /ui);;
            project-tools) args+=(--setenv KEA_PROJECT_TOOLS /project-tools);;
            global-tools) args+=(--setenv KEA_GLOBAL_TOOLS /global-tools);;
        esac
    fi
    shift
done
exec /usr/bin/timeout -k 2 "$deadline" /usr/bin/bwrap "${args[@]}" /bin/bash --noprofile --norc -c "$bootstrap" bootstrap 128
