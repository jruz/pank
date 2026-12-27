set working-directory := '..'

add name base:
    nu scripts/worktrees.nu add {{ quote(name) }} {{ quote(base) }}

list:
    nu scripts/worktrees.nu

[arg('delete-remote', long='delete-remote', value='--delete-remote')]
merge name title delete-remote='':
    nu scripts/worktrees.nu merge {{ quote(name) }} {{ quote(title) }} {{ delete-remote }}

[arg('delete-remote', long='delete-remote', value='--delete-remote')]
remove name delete-remote='':
    nu scripts/worktrees.nu remove {{ quote(name) }} {{ delete-remote }}
