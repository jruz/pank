set working-directory := '..'

add NAME BASE:
    nu scripts/worktrees.nu add {{ quote(NAME) }} {{ quote(BASE) }}

list:
    nu scripts/worktrees.nu

[arg('delete-remote', long='delete-remote', value='--delete-remote')]
merge NAME TITLE delete-remote='':
    nu scripts/worktrees.nu merge \
        {{ quote(NAME) }} {{ quote(TITLE) }} {{ delete-remote }}

[arg('delete-remote', long='delete-remote', value='--delete-remote')]
remove NAME delete-remote='':
    nu scripts/worktrees.nu remove {{ quote(NAME) }} {{ delete-remote }}
