(define (theme)
  "color border #8ab4f8
color panel #262626
color text #e4e4e4
color code #2d3340
color accent #8ab4f8
color keyword #c6a0f6
color string #b1d68b
color number #efb080
color muted #a1a1a1
color message #191919
color warning yellow")

(define theme-styles
  "target chat.user.background bg:message
target chat.user.text fg:text
target chat.agent.background bg:panel
target chat.agent.text fg:text
target chat.code.background bg:code
target chat.code.language fg:muted italic
target chat.heading fg:accent bold
target chat.subheading fg:keyword bold
target chat.inline_code fg:accent
target chat.bold bold
target chat.italic italic
target chat.strike strike
target chat.link_label bold
target chat.quote fg:muted italic
target chat.link fg:accent underline
target chat.bullet fg:accent
target chat.table.header fg:accent bold
target chat.table.border fg:muted
target syntax.text fg:text
target syntax.type fg:string
target syntax.operator fg:keyword
target syntax.punctuation fg:muted
target syntax.property fg:accent
target syntax.variable fg:text
target syntax.keyword fg:keyword
target syntax.number fg:number
target syntax.string fg:string
target syntax.comment fg:muted
target syntax.function fg:accent
target activity.spinner fg:accent
target activity.reasoning fg:accent
target activity.retry fg:number
target activity.agent fg:keyword
target activity.tool.name fg:accent bold
target activity.tool.command fg:reset
target activity.tool.duration fg:muted
target activity.tool.success fg:string
target activity.tool.running fg:number
target activity.tool.error fg:number bold
target activity.tool.unknown fg:muted
target tools.name fg:accent bold
target tools.command fg:reset
target tools.duration fg:muted
target tools.success fg:string
target tools.running fg:number
target tools.error fg:number bold
target tools.unknown fg:muted
target input.border fg:border
target input.text fg:text
target input.scroll-label fg:accent
target input.scrolled fg:warning
target input.working fg:accent
target messages.hint fg:yellow
target messages.cache fg:yellow
target messages.error fg:red
target status.label fg:darkgray
target status.value fg:reset
target status.meter fg:cyan
target status.warning fg:yellow
target status.error fg:red")

(define theme-overrides "")
(define (theme-color! name value)
  (set! theme-overrides (string-append theme-overrides "\ncolor " name " " value)))
(define (theme-target! name style)
  (set! theme-overrides (string-append theme-overrides "\ntarget " name " " style)))
(define (theme-source)
  (string-append (theme) "\n" theme-styles theme-overrides))
