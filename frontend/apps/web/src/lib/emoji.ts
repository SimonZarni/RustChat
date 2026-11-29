export type EmojiEntry = { emoji: string; name: string }
export type EmojiGroup = { name: string; items: EmojiEntry[] }

const entries = (pairs: string): EmojiEntry[] => pairs.trim().split('\n').map((line) => {
  const [emoji, ...name] = line.trim().split(' ')
  return { emoji: emoji!, name: name.join(' ') }
})

/** A compact set of commonly used emoji. Names are what the picker searches and what screen readers announce. */
export const EMOJI_GROUPS: EmojiGroup[] = [
  { name: 'Smileys', items: entries(`
😀 grinning face
😃 smiling face with big eyes
😄 smiling face with smiling eyes
😁 beaming face
😆 grinning squinting face
😅 grinning face with sweat
😂 face with tears of joy
🤣 rolling on the floor laughing
🙂 slightly smiling face
😉 winking face
😊 smiling face with blushing cheeks
😇 smiling face with halo
🥰 smiling face with hearts
😍 smiling face with heart eyes
🤩 star struck
😘 face blowing a kiss
😋 face savoring food
😛 face with tongue
😜 winking face with tongue
🤪 zany face
🤔 thinking face
🤗 hugging face
🤭 face with hand over mouth
😐 neutral face
😑 expressionless face
😶 face without mouth
🙄 face with rolling eyes
😏 smirking face
😬 grimacing face
😌 relieved face
😴 sleeping face
🤤 drooling face
😎 smiling face with sunglasses
🤓 nerd face
🥳 partying face
😕 confused face
😟 worried face
😮 face with open mouth
😲 astonished face
😳 flushed face
🥺 pleading face
😢 crying face
😭 loudly crying face
😱 face screaming in fear
😤 face with steam from nose
😡 enraged face
🤯 exploding head
🥱 yawning face
🤒 face with thermometer
🤕 face with head bandage
🤢 nauseated face
🤮 face vomiting
🥵 hot face
🥶 cold face
😷 face with medical mask
🙈 see no evil monkey
🙉 hear no evil monkey
🙊 speak no evil monkey
`) },
  { name: 'Gestures', items: entries(`
👍 thumbs up
👎 thumbs down
👌 ok hand
✌️ victory hand
🤞 crossed fingers
🤟 love you gesture
🤘 sign of the horns
👈 backhand index pointing left
👉 backhand index pointing right
👆 backhand index pointing up
👇 backhand index pointing down
☝️ index pointing up
✋ raised hand
🖐️ hand with fingers splayed
👋 waving hand
🤝 handshake
👏 clapping hands
🙌 raising hands
🙏 folded hands
💪 flexed biceps
🤷 person shrugging
🤦 person facepalming
🙋 person raising hand
`) },
  { name: 'Hearts and symbols', items: entries(`
❤️ red heart
🧡 orange heart
💛 yellow heart
💚 green heart
💙 blue heart
💜 purple heart
🖤 black heart
💔 broken heart
💕 two hearts
💖 sparkling heart
💯 hundred points
✨ sparkles
⭐ star
🌟 glowing star
🔥 fire
💥 collision
💫 dizzy
💤 zzz
💬 speech balloon
💭 thought balloon
✅ check mark button
❌ cross mark
❗ exclamation mark
❓ question mark
⚠️ warning
🚫 prohibited
➕ plus
➖ minus
♻️ recycling symbol
`) },
  { name: 'Animals and nature', items: entries(`
🐶 dog face
🐱 cat face
🐭 mouse face
🐰 rabbit face
🦊 fox
🐻 bear
🐼 panda
🐨 koala
🐯 tiger face
🦁 lion
🐸 frog
🐵 monkey face
🐔 chicken
🐧 penguin
🦉 owl
🦄 unicorn
🐝 honeybee
🦋 butterfly
🐢 turtle
🐙 octopus
🐬 dolphin
🌸 cherry blossom
🌹 rose
🌻 sunflower
🌲 evergreen tree
🌈 rainbow
☀️ sun
🌙 crescent moon
☁️ cloud
⚡ high voltage
❄️ snowflake
🌊 water wave
`) },
  { name: 'Food and drink', items: entries(`
🍎 red apple
🍌 banana
🍇 grapes
🍓 strawberry
🍉 watermelon
🍑 peach
🥑 avocado
🍕 pizza
🍔 hamburger
🍟 french fries
🌮 taco
🍜 steaming bowl
🍣 sushi
🍩 doughnut
🍪 cookie
🎂 birthday cake
🍫 chocolate bar
🍿 popcorn
☕ hot beverage
🍵 teacup without handle
🍺 beer mug
🍷 wine glass
🥂 clinking glasses
`) },
  { name: 'Activities and objects', items: entries(`
🎉 party popper
🎊 confetti ball
🎁 wrapped gift
🎈 balloon
🏆 trophy
🥇 first place medal
⚽ soccer ball
🏀 basketball
🎮 video game
🎯 direct hit
🎵 musical note
🎧 headphone
🎤 microphone
📷 camera
💻 laptop
📱 mobile phone
💡 light bulb
📌 pushpin
📎 paperclip
📝 memo
📚 books
🔒 locked
🔑 key
⏰ alarm clock
💰 money bag
🛠️ hammer and wrench
`) },
  { name: 'Travel and places', items: entries(`
🚀 rocket
✈️ airplane
🚗 automobile
🚲 bicycle
🏠 house
🏖️ beach with umbrella
🏔️ snow capped mountain
🗺️ world map
🌍 globe showing europe and africa
🌎 globe showing americas
🌏 globe showing asia and australia
`) },
]

export const ALL_EMOJI: EmojiEntry[] = EMOJI_GROUPS.flatMap((group) => group.items)

/** Emoji whose name contains every word typed. */
export function searchEmoji(query: string): EmojiEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (words.length === 0) return []
  return ALL_EMOJI.filter((entry) => words.every((word) => entry.name.includes(word)))
}

const RECENT_KEY = 'rustchat:recent-emoji'
const MAX_RECENT = 8

export function readRecentEmoji(): EmojiEntry[] {
  try {
    const stored = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]') as unknown
    if (!Array.isArray(stored)) return []
    return stored.flatMap((emoji) => ALL_EMOJI.filter((entry) => entry.emoji === emoji)).slice(0, MAX_RECENT)
  } catch { return [] }
}

/** Remembers a pick, newest first, without repeats. */
export function rememberEmoji(emoji: string) {
  try {
    const next = [emoji, ...readRecentEmoji().map((entry) => entry.emoji).filter((value) => value !== emoji)].slice(0, MAX_RECENT)
    localStorage.setItem(RECENT_KEY, JSON.stringify(next))
  } catch { /* Recent emoji are a convenience; storage may be unavailable. */ }
}
