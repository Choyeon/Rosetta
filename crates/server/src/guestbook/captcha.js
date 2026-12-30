// Only active on the anonymous form when the site's CAPTCHA switch is on.
const group = document.querySelector('#guestbook-captcha')
const key = group.querySelector('[name="captcha_key"]')
const answer = group.querySelector('[name="captcha_code"]')
const image = group.querySelector('img')
const refresh = group.querySelector('button')
const submit = group.form.querySelector('[value="publish"]')
const error = group.querySelector('[role="alert"]')

async function loadCode() {
  refresh.disabled = true
  submit.disabled = true
  error.hidden = true
  image.hidden = true
  answer.value = ''
  key.value = ''
  try {
    const response = await fetch('/api/captcha', {cache: 'no-store'})
    if (!response.ok) throw new Error()
    const data = await response.json()
    if (!/^[0-9a-f]{32}$/.test(data.key)) throw new Error()
    image.src = '/api/captcha/' + data.key + '/image'
    await image.decode()
    key.value = data.key
    image.hidden = false
    submit.disabled = false
  } catch {
    error.hidden = false
  } finally {
    refresh.disabled = false
  }
}

refresh.addEventListener('click', loadCode)
loadCode()
